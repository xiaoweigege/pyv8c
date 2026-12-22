# W0–W10 架构审查与性能复测

审查基准：`c2f4203`，对照 W0 前的 `2147eb5`、A8（`d73f00e`）和 W6–W9 的阶段产物（W9 为 `2b13dd3`）。本文保留整改前的原始结果和当时的源码行号。后续修复及复测见 [R1–R9 验收](PLAN.md#r1r9-验收)。

**建议保留现有分层，先修消息、观察者和网络对象的归属，再扩大延迟安装。** 已复现的严重问题来自丢失接收者或任务身份、把传输结束当成对象销毁、以及共享队列与按 Realm 清理不一致。常规 Web API 仍走 V8 → C++ → Rust。四阶段 64 页实测中，每页 CPU 随功能扩展上升。空白导航也有同样趋势，单独改变原型安装时机能显著降低建 Realm 成本。

## 1. 先处理的正确性问题

### P0 · W9 端口转移会把 Window 消息发给旧端口

在同一个脚本内执行下列操作，等两个来源各自的任务有机会执行。只比较目的地和消息内容，不要求任务源之间有固定全序。

```js
globalThis.log = [];
const c = new MessageChannel();
c.port1.onmessage = e => log.push('old:' + e.data);
c.port2.postMessage('port');
const moved = structuredClone(c.port1, {transfer: [c.port1]});
moved.onmessage = e => log.push('moved:' + e.data);
window.addEventListener('message', e => log.push('window:' + e.data));
window.postMessage('window', '*');
```

Chrome 145、154 都交付 `moved:port` 和 `window:window`。两种 Python × 两套 IDL 都交付 `old:window` 和 `moved:port`，并报告 `Could not take queued message`。旧监听器读到了错误来源的消息。

- [转移](../src/rust/bindings/src/messaging.rs#L285)移除 handle 并 [detach](../src/rust/bindings/src/messaging/broker.rs#L126)，没有撤销旧队列里的 `(target, endpoint)`。[出队](../src/rust/bindings/src/messaging.rs#L179)丢掉 endpoint，[查找](../src/rust/bindings/src/messaging/delivery.rs#L31)又把找不到的非零 target 回退为 Window，旧票据因而能消费 Window 的包。
- 修复：在 Rust 转移提交时取消旧通知而保留端点里的消息，出队复核 target、endpoint、Realm 和有效绑定。只有明确的全局目标能取 Window 队列。失效通知只丢弃自身。复用现有队列和取消规则，验证连续转移、关闭、未启动端口及 transfer 失败时旧端口仍有效。

### P0 · W9 端口被过早释放，未读取端口却残留

[创建通道](../src/rust/bindings/src/messaging.rs#L189)立即登记两个 Rust 对象。getter 返回普通 Object，没有使用[保活同一对象的 V8 边](../src/cpp/bridge/data.cpp#L132)。[弱回调](../src/cpp/bridge/bindings.cpp#L106)删除已读取端口时，通道还存着旧 ID。反过来，从未读取的端口没有弱回调，释放通道仅删除映射，[Realm 退役](../src/rust/bindings/src/messaging.rs#L236)清理连接但未从 `Session.objects` 删除这批对象。

原生独立 Session，145 和 154 均复现。只保留 `ch`、执行 `ch.port1.extra = 123` 后强制 V8 GC，再次读取报 `TypeError: Invalid data arguments`。随后丢弃通道并 GC，未读端口仍有 1 个。用 `bindings_is_native` 在该受控 Session 已分配的 ID 范围内逐一核对，结果如下。

| 每批 4,096 个新通道，批后强制 GC | Rust 端口净增 | 累计残留 |
|---|---:|---:|
| 两端都读 | 0 | 1 |
| 只读一端 | 4,096 | 4,097 |
| 两端都不读 | 8,192 | 12,289 |
| 退役 Realm 并再次 GC | 0 | 12,289 |

此时 V8 wrapper 和 Rust MessageChannel 同为 0。残留范围是存活的 Session，不能推断 Browser 销毁后仍泄漏。建议 Rust 先创建 endpoint，按首次访问物化端口，复用 SameObject 保存通道到端口的边。释放时区分未物化、已交给 JS、在途转移和已关闭端口，不可在通道 GC 时无条件关闭两个端口。

### P0 · W4/W7 中断后同源子页面观察者失去通知

[子 Context 复用父微任务队列](../src/cpp/bridge/realms.cpp#L55)，但 [Rust 以 Realm 分批](../src/rust/web/src/observers.rs#L190)，[V8 以 Context 保存待投递集合](../src/cpp/bridge/observers.cpp#L140)。[终止恢复](../src/cpp/runtime/host.cpp#L162)只对顶层调用 [ResetDelivery](../src/cpp/bridge/bindings.cpp#L55)。

父子各注册一个观察自身 body 属性的 MutationObserver。先安排一个不会返回的微任务，再给两个 body 写入 old 属性。宿主以 50 ms 限时执行，收到 TimeoutError 后再给两者写 new。两版 IDL × 两种 Python × 每种情形 5 轮，结果均一致：

| 情形 | 下一次检查所见回调 | 子观察者 takeRecords() |
|---|---|---|
| 不超时 | a:old、b:old、a:new、b:new | 空 |
| 微任务中超时 | 只有 a:new | old、new |
| 同步脚本尾部超时 | b:old、b:new、a:new | 空 |

在微任务中超时后，旧 pending 非空，新变更不会再排通知。同步脚本超时则有子页面旧记录迟到。建议由 Rust 按共享微任务队列维护一次通知批次及代次，记录各观察者所属 Realm。终止时仅重置失效批次的记录、入队标记和对应 V8 保活，不能把所有子 Realm 的网络、定时器和 Promise 一起清空。

### P0 · W6 同一请求的状态随调用 Realm 改变

- **XHR。** 在同源子窗口构造 `a = new w.XMLHttpRequest()` 并 `a.open('GET','/echo')`，读取 `a.readyState` 为 1。用父窗口 `XMLHttpRequest.prototype` 上的同名 getter 调用 `get.call(a)` 却得到 0。[传入调用 Context](../src/cpp/bridge/data_inputs.cpp#L357)后，[Rust 按 Realm 查找，缺失即创建默认 Client](../src/rust/bindings/src/data/xhr.rs#L152)。应在构造时将对象 ID 与唯一 Client、所有者 Realm 绑定，借用调用只能查找原对象，不能静默新建。
- **Fetch 中止。** 子窗口创建 Blob URL，并用父级信号发起 `w.fetch(url, {signal: c.signal})`。父级同一个脚本内 `c.abort(123)` 抛 `Failed to apply engine actions`，80 ms 观测窗口内未收到拒绝。[Rust 跨所有时间线找请求](../src/rust/bindings/src/data/network.rs#L119)后[只传票据](../src/rust/bindings/src/events/signals.rs#L349)，[C++ 在当前 Context 取 resolver](../src/cpp/bridge/tasks.cpp#L20)。让取消指令携带实际 owner Realm 和票据，按文档代次复核并在对应 Context 拒绝一次。覆盖同一信号取消多窗口请求、导航后迟到和用户重入。

以上网络现象在两套 IDL、两种 Python 均复现，未用新增 Chrome 探针验收。未结算只描述观测窗口，不能由此推断无限等待。

## 2. 事件、状态及跨语言边界

### P1 · 事件对象、投递和检查点必须分开

下表使用同一回环页面，Chrome 145.0.7632.162、154.0.8030.0 串行对照，pyv8c 使用匹配 IDL、3.15 和 3.15t。未将原型反射测试当成行为测试。

| 场景 | 两版 Chrome | 当前 pyv8c | 处理位置 |
|---|---|---|---|
| Window message 首个监听器排 Promise | A、微任务、B | A、B、微任务 | [任务入口](../src/cpp/bridge/tasks.cpp#L170)传 false，[DeliverMessage](../src/cpp/bridge/clone.cpp#L361)忽略参数，[DispatchNativeEvent](../src/cpp/bridge/effects.cpp#L369)又固定 false，覆盖了 Rust Host 回调边界 |
| 保存收到的 MessageEvent，稍后在 timer 再读 | data、ports、source、origin 仍可读 | 四项均 TypeError，端口事件 data 也由 42 变成 TypeError | [finish_message](../src/rust/bindings/src/messaging/delivery.rs#L162)在派发结束删除了 [getter 依赖的元数据](../src/rust/bindings/src/events.rs#L320) |
| 只用 addEventListener 注册端口，稍后才 start | 第一条在 start 之后交付 | 在 start 之前就交付 | [普通监听器注册](../src/rust/bindings/src/events.rs#L273)错误地启动端口，应区分显式 start 和 onmessage 赋值 |
| 父窗口 postMessage.call(子窗口, …)，另作直接调用对照 | 两条都给子窗口 | 借用发给父窗口，直接调用给子窗口 | [GlobalReceiver](../src/cpp/bridge/indexed.cpp#L297)已找到目标，图序列化[丢掉该 Realm](../src/cpp/bridge/data_inputs.cpp#L352)并[从当前 Context 重建](../src/cpp/bridge/clone.cpp#L302)，[Rust 回退](../src/rust/bindings/src/messaging.rs#L343) |
| 父 DOM 变更 → Promise → 同源子 DOM 变更 | 父观察者、子观察者、Promise | 父观察者、Promise、子观察者 | 与终止恢复共用上节批次修复 |
| 同步 CustomEvent.detail 身份 | 派发中和结束后均相同 | 相同 | 保留该对照，不能对所有派发强制 checkpoint |

消息结束只释放传输缓冲和未发布的接收对象。事件信息随 wrapper 回收，data 和 ports 继续留在 V8。首版探针用 `location.origin` 比较来源，当前 Window.location 为占位，不能用该表达式判断派发中的 origin。改用本地页面给出的预期字符串后，派发中四项正常，结束后仍全部报错。同步脚本的 `dispatchEvent` 自测顺序为 A、B、同步返回、微任务。

**W9 引入了一个可独立复现的 C++ 业务判断错误。** `const x=[1,2], s=AbortSignal.abort(x)` 后 `s.reason` 是 1，`s.throwIfAborted()` 抛出的却仍是 x。W6、W7 的 reason 身份正确。W9 [用数组长度猜测内部消息载荷](../src/cpp/bridge/effects.cpp#L562)，而 [reason 同样返回 Detail](../src/rust/bindings/src/events/signals.rs#L388)。加上 [related 同时用于引用边](../src/cpp/bridge/effects.cpp#L508)，普通用户值、内部槽位和保活 ID 相互混淆。应按 Rust 明确给出的“整值 / 内部槽”读取，引用边单独编码，禁止 C++ 按页面值形状推断业务类型。

### P1 · 两条事实源已产生不一致

| 事实 | 复现与归因 | 收敛方式 |
|---|---|---|
| Profile Cookie | 外链 theme.js 响应设置普通 `theme=blue`。T8、A8、W6 在脚本内、原页面、新页面均可读，W7、W9、W10 前两处为空，只有新页面可读。另用回环 Fetch 验证：后续 HTTP 携带新 Cookie，旧 document.cookie 仍为空 | [网络 Jar](../src/rust/core/src/network.rs#L341)持续更新，[解析快照](../src/rust/core/src/document.rs#L88)与 [DOM getter](../src/rust/web/src/tree.rs#L382)只保留旧值。由 Profile Jar 提供按有效文档 URL 过滤的脚本视图，或用含过期时间的版本缓存。保留 HttpOnly、路径和来源限制，不向 JS 暴露原始响应头 |
| 有效环境与覆盖值 | `profile.web_api_overrides.configure({'Navigator.languages':['de-DE','en']})` 后，连续两次获取不相等且未冻结，T8 起已经存在。保护成员 Window.navigator 配置时成功，创建页面时才失败 | [PyO3](../src/rust/pyv8c/src/lib.rs#L212)合并环境后仍将固定值登记为覆盖，[V8 优先匹配覆盖](../src/cpp/bridge/bindings.cpp#L167)并[每次 JSON 解析](../src/cpp/bridge/overrides.cpp#L39)。环境项只更新有效环境，走正常 getter。把[禁止覆盖规则](../src/rust/bindings/src/overrides.rs#L94)编入只读目录，在配置时原子拒绝 |

### ABI 和组件边界

按 `src/abi/*.h` 中去重的 `nr_*`、`bindings_*` 函数声明计数。它们不是一次页面调用的往返数，也不是全都导出至 DLL。另有 version、catalog、resources、resource_complete 四个内部绑定声明在 C++ 源目录。

| 层 | T8 | A8 | W9 | W10 | 审查结论 |
|---|---:|---:|---:|---:|---|
| Host SDK（不含 engine） | 31 | 31 | 31 | 31 | 外部契约稳定，Python 使用 host-client，不再经过一轮公共 SDK |
| Engine | 16 | 18 | 18 | 20 | W10 新增不透明 Profile 句柄的创建和销毁，均在同一 DLL，保留 |
| bindings | 20 | 42 | 63 | 63 | 大多对应 V8 需要的操作和生命周期。未找到按名称无消费者、可以整项删除的入口 |
| 合计 | 67 | 91 | 112 | 114 | 不以 ABI 数量作为唯一质量指标 |

- **直接收敛。** [Delivery](../src/abi/messaging.h#L7) 的 origin 和长度无 C++ 消费者，[构建时](../src/rust/bindings/src/messaging/delivery.rs#L117)却复制了两份 UTF-16。ticket 恒等于 event.handle。只保留事件元数据及一份身份。[ReadIdl](../src/cpp/runtime/host.cpp#L70)仅转发字节和 sink，[Idl::load](../src/rust/host-client/src/idl.rs#L20)先取版本再取已含版本的目录。可合并成 Rust 单入口，保留版本校验与错误语义。改布局需同步双端尺寸、偏移和内部版本。
- **避免重复计算。** [每个覆盖项反序列化完整目录](../src/rust/host-client/src/idl.rs#L77)，[非环境覆盖也会重建网络](../src/pyv8c/sync_api.py#L190)，[每次建页](../src/pyv8c/sync_api.py#L256)又传完整环境给 [merge_overrides](../src/rust/pyv8c/src/lib.rs#L91)。目录按 Browser 索引，环境按 Profile 冻结并复用，无变化不重建。普通 [languages](../src/rust/bindings/src/service.rs#L457) 即使命中 V8 私有缓存也已克隆、编码和[构造字符串](../src/cpp/bridge/service.cpp#L169)。只对计划保证不可变的值提前命中缓存。
- **先按实测改数据通道。** [Request/Response 消费正文](../src/rust/bindings/src/data/http.rs#L274)将 Blob 复制成 Vec，然后[复制给可写 V8 缓冲区](../src/cpp/bridge/data.cpp#L46)。前者可复用 [Storage::Blob](../src/rust/bindings/src/data/result.rs#L113) 租约。宿主 `page.request()` 的 [Slot::wait](../src/rust/host-client/src/operation.rs#L58) 克隆含 Vec 的 Response，多等待者可共享只读结果。这两条是不同路径。
- **保留必要隔离。** [资源收集](../src/rust/host-client/src/engine.rs#L216)复制只在 emit 内有效的数据，[回投](../src/rust/bindings/src/data/network.rs#L319)把借用正文放入异步队列。没有所有者和释放约定前不能改传裸指针。文档 [snapshot](../src/rust/core/src/document.rs#L36) 到 [Mount](../src/rust/bindings/src/service.rs#L510)、[iframe 提交](../src/rust/bindings/src/service/loading.rs#L296)和[资源元数据](../src/rust/host-client/src/owner/resources.rs#L131)存在 JSON 往返，尚未单独量出占比，不建议先改传输格式。
- **保留引擎职责。** [Service 预检](../src/cpp/bridge/service.cpp#L125)发生在可能重入的 JS 转换之前，[Rust 再检查](../src/rust/bindings/src/service.rs#L416)是内部函数调用。前后校验不能一概删除。[Rust 定时器](../src/rust/bindings/src/timing.rs#L80)与 V8 回调根、DOM 树与包装器引用边、存储区与各 Realm 的 Storage wrapper 都是不同职责。未发现普通 API 绕回 Python 或 C++ 再建一份 DOM、定时器或网络队列。

## 3. 整页复测与导航归因

Windows x64，16 个逻辑处理器，CPython 3.15.0 / 3.15.0t，Trace 关闭。沿用 [bench_navigation.py](../tools/bench_navigation.py)：单进程、多协程、1 Browser、4 Profile、64 Page，独立回环 HTTP 服务。每页预热 2 次，5 轮 × 每页 4 次正式导航。每次校验 complete、计算结果和 DOM。各进程 4,224 个路径及次数逐一核对，32 个进程共 135,168 个请求，全部通过。每组 4 个独立进程，两个正反序配对，所有数据保留。

每个进程吞吐按 1,280 次正式导航总耗时计算，P95 从该进程 1,280 个 `goto + evaluate` 延迟取，CPU 为客户端进程 CPU 时间。运行内存为 5 轮末私有内存的中位数，非峰值。表格再取 4 个进程的各指标中位数。建页列为顺序建 64 页的毫秒/页。关闭列为 Browser 刚关闭后的私有内存，包含进程本身。

| Python | 阶段 | 建页 ms | 页/s | P95 ms | CPU ms/页 | 运行 MiB | 关闭 MiB |
|---|---|---:|---:|---:|---:|---:|---:|
| 3.15 | T8（W0 前） | 9.52 | 656.19 | 190.69 | 18.56 | 1,169.60 | 51.38 |
| 3.15 | A8（W5 后） | 10.43 | 595.27 | 192.88 | 19.87 | 1,176.20 | 50.85 |
| 3.15 | W9 | 10.80 | 616.23 | 183.32 | 21.81 | 1,100.44 | 50.78 |
| 3.15 | W10 | 11.89 | 582.37 | 189.00 | 22.74 | 1,152.31 | 52.85 |
| 3.15t | T8（W0 前） | 9.45 | 679.84 | 185.45 | 18.67 | 1,346.63 | 160.68 |
| 3.15t | A8（W5 后） | 9.96 | 633.77 | 186.41 | 20.56 | 1,337.08 | 168.27 |
| 3.15t | W9 | 11.36 | 599.25 | 194.52 | 22.43 | 1,281.13 | 164.48 |
| 3.15t | W10 | 11.03 | 562.20 | 194.99 | 23.59 | 1,285.76 | 160.84 |

- 相对 T8，W10 在 3.15 / 3.15t 的吞吐分别下降 **11.25% / 17.30%**，每页 CPU 上升 **22.53% / 26.35%**。相对 W9，吞吐下降 5.49% / 6.18%，CPU 增加 4.28% / 5.17%。P95 相对 T8 为 −0.88% / +5.14%。这组结果不足以给两种解释器排固定名次。
- 首对测试中 3.15 的 T8、A8 各有一个很慢的进程，分别为 273.8 和 51.5 页/s，A8 该进程 P95 为 7,174.7 ms，原因未定。因此补跑完整第二对，统一用中位数。W10 3.15 范围 569.7–606.2 页/s，3.15t 为 534.8–584.1 页/s。未按性能筛除进程。
- 对照使用已留存的阶段产物，非逐提交重新构建。T8 以历史 pyd 摘要核验，A8 以 W6 前基准的 pyd 和 DLL 核验，W9/W10 按各自 staging 核验。四阶段使用相同 154 IDL 和 ICU，双解释器对应同一组二进制。不能将差额全部归给某个提交。

### 空白页已经变慢

独立变体仍为 64 页。每进程 4 个场景轮转，先预热再 5 轮，每轮每页导航两次，正反各一进程。以下为两进程全部正式轮次的平均 CPU ms/页。每次导航验证结果，HTTP 场景逐一核对资源。各变体有 GC 和执行顺序噪声，不能把相邻列简单相减当成某个函数耗时。

| Python | 阶段 | about:blank | 纯 HTML | 两段内联脚本 | 两个外链脚本 |
|---|---|---:|---:|---:|---:|
| 3.15 | T8 | 16.93 | 18.37 | 18.64 | 17.47 |
| 3.15 | W10 | 19.87 | 20.95 | 21.96 | 22.27 |
| 3.15t | T8 | 17.09 | 19.85 | 18.99 | 18.69 |
| 3.15t | W10 | 21.52 | 22.35 | 22.62 | 23.03 |

### 主要可干预成本：有 Rust 实现就提前创建整个接口

[链接规则](../src/rust/bindings/src/plan.rs#L152)将拥有任意 `slot.kind >= GLOBAL_THIS` 的接口设置为非延迟。154 各阶段覆盖记录中，至少有一个 Rust、环境或全局引用动作的声明接口从 W0 的 15 个，经 W5 的 38、W6 的 46、W7 的 50、W8 的 61、W9 的 65 增至 W10 的 74 个。这不是实际构造器数。[每次导航](../src/cpp/runtime/host.cpp#L217)都建新 Realm，[模板可复用](../src/cpp/bridge/installer.cpp#L204)，但 [Materialize](../src/cpp/bridge/installer.cpp#L158)仍会递归创建父类、构造器、原型、方法和访问器。新增一个成员可能让整个接口都在每页付费。

**独立原生实验。** 复用 W10 已编译的库，在诊断进程复制接口表，实验组仅改变 62 个候选构造器的 deferred 标记。保留 Window、Document、Node、EventTarget、Event、特殊形状及需要捕获 intrinsic 的接口。每版 5 对、交替先后，每组新 Isolate，预热 12 次后连续替换 100 个空白 Realm，取每组均值的中位数。未改 Rust 源计划、生产二进制或归档。

| IDL | 组别 | 挂载后构造器 | 其非实例成员行 | 建 Realm ms | Mount ms | 退役 ms | 进程 CPU ms/次 |
|---|---|---:|---:|---:|---:|---:|---:|
| 145 | 当前 | 109 | 2,077 | 8.74 | 0.63 | 0.008 | 20.94 |
| 145 | 扩大延迟 | 50 | 1,040 | 6.28 | 0.51 | 0.007 | 16.72 |
| 154 | 当前 | 110 | 2,150 | 9.32 | 0.69 | 0.010 | 22.03 |
| 154 | 扩大延迟 | 51 | 1,081 | 6.56 | 0.55 | 0.008 | 16.25 |

建 Realm 为墙钟时间，进程 CPU 含 V8 后台工作，不能相加。实验最后检查 document.body、DOMRect、MessageChannel 和 Event 能使用。它证明安装时机对成本影响大，不代表全站收益。正式方案应由 Rust 链接器按启动依赖决定预安装，复用 [EnsureBrand](../src/cpp/bridge/installer.cpp#L254)。需补首次读取、删除或遮蔽全局构造器后首次创建对象、属性顺序、intrinsic 篡改、跨 Realm 原型和 Trace 三模式对照，并用相同整页基准确认是否只是转移成本。

## 4. 高频调用与规模效应

### 宿主调用和 JS 内部调用分开测

宿主调用复用 [bench.measure](../src/tests/bench.py#L18)，每个表达式预热 50 次，再逐次计时并校验 2,500 次。下表保留正反序两个进程各自的中位数，单位 µs/次。

| 表达式 | 3.15 T8 | 3.15 W10 | 3.15t T8 | 3.15t W10 |
|---|---:|---:|---:|---:|
| `1+1` | 9.0 / 8.9 | 9.0 / 2.9 | 8.9 / 8.9 | 8.9 / 9.0 |
| `document.getElementById('x').textContent` | 12.7 / 12.2 | 12.8 / 12.9 | 12.2 / 11.9 | 12.3 / 12.7 |

短脚本没有一致的明显回退。`1+1` 的进程 P99 为 23.8–76.2 µs，3.15 W10 两次结果差别很大，不能据此认定宿主路径提速。

下表改用一次 evaluate 内的 JS 循环。缓存元素、navigator、context 等接收者；预热 3,000 次，5 轮各 10 万次（事件 1 万次），校验结果及监听器调用次数。取两个进程各自中位数的平均值，单位 ns/次。包含 JS 循环、V8 转换、Rust 执行和返回值处理，**不是纯 ABI 耗时**。破折号表示本次未在 T8 测该项。

| 操作 | 3.15 T8 | 3.15 W10 | 3.15t T8 | 3.15t W10 |
|---|---:|---:|---:|---:|
| `rect.x` | 124.8 | 121.1 | 112.1 | 108.8 |
| `nav.userAgent.length` | 509.6 | 567.8 | 480.9 | 549.5 |
| `nav.languages.length` | 1,064.6 | 1,246.8 | 1,080.7 | 1,202.8 |
| `el.getAttribute('data-x').length` | 556.7 | 746.7 | 564.1 | 666.0 |
| `document.getElementById('x')===el` | 1,207.2 | 1,305.3 | 1,209.3 | 1,276.3 |
| `!!document.body` | 805.4 | 851.5 | 818.2 | 873.6 |
| `ls.getItem('x').length` | — | 636.0 | — | 650.4 |
| `ctx.globalAlpha` | — | 252.9 | — | 257.9 |
| `dispatchEvent`，一个监听器 | — | 1,341.4 | — | 1,378.5 |

[Service 参数解码](../src/rust/bindings/src/service.rs#L155)收集 Vec，文本由 UTF-16 转为 Rust String；[返回前](../src/rust/bindings/src/service.rs#L565)普通 getter 也经过 finish_links 和 collect_resources。[Data 入口](../src/rust/bindings/src/data.rs#L214)克隆计划 Arc，取出槽位和成员名，将参数收集为 Vec。空 Vec 不一定分配堆内存。建议先测小参数内联和只读路径，由 Rust 链接计划标记可能产生的副作用。返回包装器仍可能需要新引用边，不能按 getter 名义跳过所有后处理。

### W1/W2 静态列表使连续删除接近平方增长

以下专项均用 W10，独立页面，预热一轮，取五轮中位数。先在未连接的根下建 N 个 i 元素，JS 数组保留全部节点。实验组额外保留 `root.querySelectorAll('i')`；从尾到头移除全部节点。计时不含建树和查询，检查根已空、列表长度和首尾节点身份。

| N | 3.15 仅数组 ms | 3.15 另持列表 ms | 3.15t 仅数组 ms | 3.15t 另持列表 ms |
|---:|---:|---:|---:|---:|
| 250 | 0.728 | 11.243 | 0.741 | 11.260 |
| 500 | 1.437 | 41.887 | 1.434 | 41.883 |
| 1,000 | 2.771 | 177.481 | 3.082 | 172.582 |
| 2,000 | 5.240 | 701.013 | 5.657 | 726.931 |

2,000 个节点时相差约 134 / 129 倍。[Rust](../src/rust/bindings/src/service/graph.rs#L212)知道哪些列表受到影响，却对每次移动都遍历整个静态列表重新求根并发送全套 Snapshot 引用边。[V8](../src/cpp/bridge/links.cpp#L24)保活旧集合后[重建 Set](../src/cpp/bridge/links.cpp#L81)。应记录列表成员对应根及每根的引用数，只发送从 0 到 1 或从 1 到 0 的变化。先加新边再撤旧边，同时验证强制 GC、跨文档收养、多个列表交叠及列表顺序。无需改变静态列表的可见成员。

### 其他能随输入规模放大的路径

下表单位为 **µs/次**，每个单元依次列出对应场景。均校验结果，不能把压力场景的绝对时间外推为普通页面中各模块的占比。

| 路径与每轮样本 | 3.15 | 3.15t |
|---|---:|---:|
| 1,000 次 setAttribute；无关观察者 0 → 1,000 个 | 1.024 → 6.740 | 1.059 → 7.699 |
| 200 个子元素，offsetWidth + 已持有的 computed style.width；命中 / 改父 class / 改未连接节点 class | 2.154 / 7,594.8 / 7,714.7 | 2.167 / 7,721.5 / 7,929.6 |
| XHR arraybuffer 完成后取 128 次；1 KiB / 64 KiB / 1 MiB / 4 MiB | 1.160 / 3.234 / 188.977 / 601.624 | 1.842 / 2.947 / 175.402 / 592.765 |
| Storage 枚举 50 次；同长度普通字符键 / 控制字符键 | 32.294 / 2,281.998 | 26.868 / 16,248.498 |

- **W4。** [观察者匹配](../src/rust/web/src/observers.rs#L141)遍历观察者和登记项，即使各观察者的目标都与写入节点无关。可按目标、祖先与暂时观察登记索引，保留原有记录合并及回调顺序。
- **W8。** [失效与重算](../src/rust/web/src/tree/style.rs#L69)按所属 Document 丢弃整个快照，下次读取同时触发级联和布局。缓存组每轮读 10,000 次，修改组每轮交替写读 24 次。未连接节点的变化和修改父元素几乎一样贵。应先隔离未连接子树的变更，再分开样式与几何失效；重新插入、移出和收养时检查新旧文档。
- **W6。** 用 Blob URL 异步完成请求后，128 次读取均与首次返回的对象严格相等，但 [Rust 已经复制整份正文](../src/rust/bindings/src/data/xhr.rs#L95)才返回 Cached，[V8 随后才校验 token](../src/cpp/bridge/data.cpp#L95)。可提前核对 token，或用现有不可变 Blob 租约延迟复制。重新 open 和 abort 时同步失效，首次创建可写 JS 缓冲区仍应与原始正文隔离。
- **W10。** 仅一个 16,384 个 UTF-16 单元的键。每次执行 `Object.getOwnPropertyNames(localStorage).includes(k)`，分别使用重复的 a 和 U+0001。这是极端输入。[Rust 取得同源存储锁](../src/rust/web/src/storage.rs#L44)后[逐个控制字符格式化并编码 JSON](../src/rust/bindings/src/service/indexed.rs#L167)，[V8 再解析](../src/cpp/bridge/indexed.cpp#L269)。建议锁内只取最小快照，复用类型化 UTF-16 字符串表和偏移，验证孤立代理项、保留名及并发更新。两种 Python 的差距不构成 GIL 因果证据。

## 5. 关闭、GC 与资源记账

每种 Python 在同一个进程连续 8 轮创建和关闭 Browser。每轮 1 Profile、4 Page，每页 3 次本地 loader 导航。每次创建 iframe、Worker、MessageChannel、长 interval、MutationObserver、Storage 和 Canvas，校验新文档没有旧全局变量且 Worker 和端口的回包之和正确。退出 Browser 后调用 Python GC，250 ms 后采样。下表的线程数、Windows 句柄和私有内存均为进程值。

| Python | 线程：初始 → 活跃 → 关闭 | 句柄：初始 → 活跃 → 关闭 | 私有内存 MiB：初始 → 首轮关闭 → 第八轮关闭 |
|---|---|---|---|
| 3.15 | 20 → 31 → 20 | 126 → 152 → 126 | 29.54 → 39.59 → 39.87 |
| 3.15t | 20 → 31 → 20 | 127 → 153 → 127 | 80.61 → 91.64 → 83.73 |

每轮关闭后的线程和句柄都回到起点。3.15t 第二轮关闭为 80.84 MiB，之后小幅增长。八轮结果不能排除慢增长；整个 Browser 关闭能释放资源，也不排除长寿命 Session 内的端口残留。

- **Worker：潜在延迟释放。** [正常完成](../src/rust/host-client/src/owner/resources.rs#L255)和[最终清理](../src/rust/host-client/src/owner/worker.rs#L169)都能 join 线程。但 [Worker 完成判断](../src/rust/bindings/src/messaging.rs#L103)依赖整个 Realm 的可运行状态，[派发结束](../src/rust/bindings/src/messaging/delivery.rs#L162)只重试当前目标。若只剩无关消息，已完成 Worker 的端点可能被延迟保留。应按 endpoint 检查剩余投递与租约，用无关端口持续发消息验证。尚未确认线程泄漏。
- **Canvas：可回收，外部内存未计入 V8。** 原生探针在 154 下创建 6 个 2,048 × 2,048 的 Canvas 各画一个像素。进程私有内存 34.99 → 131.47 → 强制 GC 后 35.07 MiB，2D 上下文 0 → 6 → 0，V8 external_memory 三次均为 0。[Rust 分配整个位图](../src/rust/web/src/tree/canvas.rs#L195)并能[随树释放](../src/rust/web/src/tree/arena.rs#L241)。建议统计实际容量变化，在 Rust 借用结束后的安全引擎边界增减 V8 外部内存记账；覆盖 resize、清空、导航和销毁，避免 GC 重入或重复记账。

## 6. 修复顺序与验收

1. **消息归属与对象寿命。** 先保留完整投递身份，修复转移、start 和跨窗口目标；把通道端口和 MessageEvent 元数据的保活绑定至对应对象。用两版 Chrome 复核目的地与可读属性，强制 GC 前后验证同一对象身份及未读端口计数，覆盖转移失败和关闭。
2. **中断恢复和跨 Realm 请求。** 按共享 Agent 统一观察者通知批次，XHR 按对象、Fetch 按 owner 与票据寻址。覆盖同步及微任务超时后继续执行、子窗口替换和取消竞态，每种至少五轮；不得吞掉真实异常或取消其他请求。
3. **值语义与状态一致性。** 去掉按数组形状推断载荷，区分宿主回调和同步派发的检查点；统一 Cookie 与有效环境的读取。补同源双页面及借用 getter 对照，不用原型测试替代实际页面结果。
4. **先改善每次导航都支付的成本，再改按规模放大的操作。** 验证按依赖延迟安装的正式实现，同时量首次使用、P95 和每页 CPU。分别优化静态列表引用边、样式失效和 XHR 缓存。用相同输入规模检查增长曲线、GC、延迟及内存，不以单次峰值作为验收。
5. **最后精简 ABI。** 去掉没有消费者的字段和重复目录读取，对重复正文复制先明确租约和撤销点；按同一增量构建目录验证双端布局、PyO3 审计和双解释器。保留跨异步边界的必要所有权交接。

### 证据范围

本次运行了专项实验和 [PyO3 审计](../tools/audit_pyo3.py)，核对 W10 同一 wheel（SHA-256：`d3d1bb74c77d0df2897af8d5d7c51d1b75b3a27e40b1816b9ef0930efc45ba8b`）与既有 3.15、3.15t 各 23 项通过记录，没有重跑生产全量。W10 原有 12 组 Chrome 对照仅证明原有场景。本次新增双版本 Chrome 对照涵盖消息、观察者等行为。补充启动 Chrome 对照 XHR、跨 Realm 取消和 Cookie 时，自动审批因工作区额度耗尽被拒；这些项目仅列 pyv8c 两种解释器、两版 IDL 的复现结果。

原始材料在本机 `build/w10/review/`，属于忽略的构建目录，不随文档发布。清理前可按以下文件复核：

| 内容 | 探针与数据 |
|---|---|
| 版本和整页 | `images.json`、`review_nav.py`、`repeat_nav.py`、`nav-*.json`、`nav_split.py`、`split-*.json` |
| 安装时机 | `realm_cost.cpp`、`realm_build.ps1`、`realm.csv`、`realm-145.csv` |
| 高频调用和规模 | `hot.py`、`hot-*.json`、`scale.py`、`scale-*.json` |
| 消息、观察者和中断 | `parity.py`、`parity-*.json`、`interrupt.py`、`interrupt-*.json` |
| 单侧补测与历史对比 | `host_only.py`、`extra-host-*.json`、`history.py`、`history.json`、`cookie.json` |
| 资源释放 | `cycles.py`、`cycles-*.json`、`gc.cpp`、`gc_build.ps1`、`gc-*.csv`、`gc-*.log` |
