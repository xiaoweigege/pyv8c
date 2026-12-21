# Web API 桥接收敛计划

## `建议.md` 架构目标及后续收敛

`建议.md` 提出的五个方向继续作为开发体验目标；B1–B8 是已有基础，不代表下列目标全部完成。当前判断如下：

| 方向 | 当前状态 | 仍需处理 |
| --- | --- | --- |
| Rust 声明式 Web API | 部分完成 | Node、Element、Response、CharacterData 已用共享声明同时生成能力签名和 Rust 行为；其余成员仍在集中表或 `web_api.rs` 中分散定义。逐接口迁移普通成员，稳定 operation ID 和动态 IDL 行为。 |
| 通用原生对象 | 基础已完成 | Rust `NativeObject` 与 C++ 对象注册/包装路径已经存在，Response 已接入；继续核对 DOM 视图、Promise 结果和未来 Headers、Storage 等对象的身份、Realm、GC 和失效约束。 |
| JS Callback/Promise 协议 | 基础已完成 | CallbackSlot、Promise/ PendingPromise 已统一基础 V8 生命周期；领域 adapter 仍负责接合和部分语义。新增能力必须复用通用句柄，继续减少重复转换和资源所有权分叉。 |
| 特殊属性声明 | 部分完成 | Rust INDEXED/NAMED 路由与 C++ 通用拦截器已覆盖集合；审查 descriptor、删除、枚举和 iterable 等协议，只有语义可通用时才扩展，不将接口特例塞入通用表。 |
| 动态 IDL 与实现分离 | 已完成基础边界 | IDL 包决定暴露与形状，Rust 能力表决定执行实现，C++ 安装链接结果；继续以 145/154 双环境和 Chrome 对照防止静态接口假设。 |

实施顺序：先扩大声明式成员覆盖并删除对应重复登记/分派（A1）；再补齐通用对象协议的审计与缺口（A2）；按实际重复点收敛 callback/Promise adapter（A3）；最后审查特殊属性协议及双版本动态 IDL（A4）。每批以现有增量 SDK 验证，不为纯登记变更触发无关全量构建；行为变更再运行对应 C++/Rust/Python 及 Chrome fixture。不得把静态接口占位数变化或消除 C++ 文件本身当作验收。

### A1：扩大 Rust 声明式成员覆盖（进行中）

首批将 Node 的 `nodeName`、`nextSibling`、`previousSibling` 和 Element 的 `tagName` 移入模块声明，沿用原 operation ID、IDL 暴露与返回类型；本轮再将 Element `removeAttribute`、`toggleAttribute` 的签名与实现迁入声明并删除重复集中路由。Document 成员仍在原集中表及 `web_api.rs`。声明式成员累计 33 项（20 个属性、13 个方法、另有 3 个 setter）。Rust core 100 项、IDL 11 项及 `embedded_v8_calls_rust` 均通过。绑定计划及 constructor/member callback-setter 快照保持不变，显式 operation ID、接口/成员总数 917/9888 均未变化。已有 C++/Rust 集成用例覆盖 sibling、nodeName、tagName 和 Element 属性方法；Chrome fixture 增加 toggle/remove 参数行为对照，Chrome 145/154 均通过。Document 声明批次出现 Comment 构造及 createComment 的 NotSupported 回归，已撤回；后续需先查明重复 Document owner 的宏展开路径，再迁移。最终 wheel 的 Python 3.15 和 3.15t 各 74 项及 13 子测试通过；3.15t 一次临时复测出现事件终止状态断言失败，单测与整套复跑通过，按偶发竞态记录而不掩盖。后续继续按简单、无 V8 身份的 getter/operation 逐个迁移；跨组件副作用和 V8 专有对象暂不强行套用声明宏。

目标是让已支持类型的 Web API 在所属 Rust 模块完成声明与实现。运行时 IDL 决定接口暴露、原型链、成员顺序及描述符。Rust 登记可执行能力、持有业务状态并决定生命周期。C++ 负责 V8 类型转换、句柄、Realm 与引擎动作。Python 保留公开 API 和显式覆盖。

| 批次 | 状态 | 工作与验收 |
| --- | --- | --- |
| B1 | 试点完成 | Element 和 Node 的 21 个已有成员由所属模块同时定义签名、读写行为与实现。复用现有生成器、操作编号和动态 IDL，无需手改 C++ 或 ABI。 |
| B2 | 已完成 | 注册表支持独立原生对象。Response 三个 getter 进入声明式分派，已验证同一 Realm 身份、跨 Realm 接收者、GC 与关闭失效。 |
| B3 | 已完成 | 共享 IDL 驱动字典字段表、序列与枚举转换，支持空到空字符串、可选参数和集中异常映射。Chrome 154 验证 getter 顺序、JS 重入、首个异常短路和默认值。 |
| B4 | 已完成 | 新增 CallbackSlot 与统一 V8 回调执行入口，事件、定时器和 MutationObserver 使用相同句柄与异常/终止分类。Rust 继续决定注册、去重、once、定时器及退役。原有嵌套、取消、GC 和终止测试通过。 |
| B5 | 已完成 | 新增当前调用 Promise 与延迟 PendingPromise 两种 V8 生命周期工具。Fetch/Response 共享结算入口，先解除持久根再执行 Resolve/Reject。测试覆盖接收 Realm、then/queueMicrotask 顺序、abort、导航取消和迟到回调。 |
| B6 | 已完成 | Rust 声明 indexed 路由，C++ 只安装通用 V8 indexed/named handlers。Chrome 154 对照 own-key 顺序、descriptor、iterator 身份、重复 id/name、数字键、length 遮蔽以及实时删除/改名。 |
| B7 | 已完成 | 事件 handler 名称/读写方向、Response body reader、字典字段及构造器适配类别由 Rust 注册表生成。移除重复的 Event handler switch、Response body-method 判断和 IDL 侧异常实现。保留 V8 专有对象与执行边界。没有增加固定布局 C ABI 字段。 |
| B8 | 已完成 | Comment/CharacterData Rust-only 路由完成。145/154 同包隔离运行；3.15 和 3.15t 各 74 项加 13 子测试通过；Chrome 145/154 的事件、Promise、集合和 Comment fixture 全等，完整 Window surface 全等。性能实测仅作为诊断，见下文。 |

日常验证复用 `build/verification` 和 `tools/verify-incremental.ps1`。各阶段记录已迁移范围及限制，见[桥接清单](../docs/WEB-API-BRIDGE-COVERAGE.md)。

## B1 验收

[Element](../src/rust/core/src/dom/web_api/element.rs) 与 [Node](../src/rust/core/src/dom/web_api/node.rs) 共 11 个属性、10 个方法，含 2 个 setter。IDL 构建脚本从 core 目录读取共享声明宏，方法体仅在 core 展开。稳定操作号在声明处指定。跨接口共享操作、构造器和专用适配器仍集中登记。

迁移前后比对 141 条成员登记及 150 个操作编号，内容一致。生成头仅改变 Route 分支排列。Rust core 100 项、IDL 11 项及 embedded_v8_calls_rust 通过。145 和 154 两套归档的 JS 探针覆盖全部试点成员、跨 Realm 借用、转换重入和观察者通知。复查 native_runtime 热构建无待执行任务。

## B2 验收

[对象表](../src/rust/core/src/dom/objects.rs) 支持由 Rust 持有、无 DOM 根的独立对象。[Response](../src/rust/core/src/dom/web_api/response.rs) 的 status、url、bodyUsed 复用编号 108、109、116。154 绑定计划只改变三个适配器。响应体移出后立即标记已消费，JSON 解析失败也不能再次读取。Fetch 创建和响应体消费仍有内部 ABI，Promise 交付留给 B5。

复用 build/verification。core 100 项、IDL 11 项、embedded_v8_calls_rust 与 runtime_http 通过。强制 GC 和会话关闭后旧 ID 均返回 UnknownObject。Python 3.15 与 3.15t 各通过 3 项定向网络测试，覆盖同源 iframe 借用 getter 和 text()、错误接收者、响应体重复消费、取消及导航移除。Ninja 再次构建无待执行任务。


本轮继续收紧 C++ wrapper registry 的调用契约：`ObjectRegistry::Wrap` 必须显式传入 `Node` 或 `Native`，`Unwrap` 必须显式选择是否只接受 Node；`WebSession::Wrap/Unwrap` 明确仅处理 DOM Node。回归覆盖同 ID/同类别复用、类别不匹配拒绝、Native 不可被当作 Node 解包、弱回调回收及关闭释放。增量 C++ `embedded_v8_calls_rust` 通过，双 ABI Python 全量（各 74 项、13 子测试）与 Chrome 145/154 execution fixture 通过。该改动只消除隐式默认类别，不改变对象身份协议；按 IDL brand 与 wrapper brand 的完整一致性、跨 Realm 保存/释放矩阵仍需继续审计，因此通用对象协议不标记为完成。

## B3–B7 验收

- 共享 Dictionary 按 Rust 生成的 Web IDL 字段顺序读取。V8 getter 每项只调用一次，迭代序列成员先转换再读取后续字段；Chrome 对元素转换异常不调用迭代器 return，探针固定该行为。同步异常保留原始 JS 值，Promise 入口将普通转换异常拒绝，终止信号继续向执行边界传播。
- CallbackSlot 不拥有浏览器注册策略，只持有一个 V8 函数 lease。事件、计时器、MutationObserver 保留 Rust 操作身份，统一调用报告和终止分类。
- Promise 只覆盖同步 V8 handle scope。PendingPromise 专用于 Fetch 异步结果。settle 前释放持久 Context 和 resolver 根。
- 索引与命名属性实现保持 V8 template handler。Rust 计算 live collection 的 length、index、named item 和 own-name snapshot。
- 本机 Chrome 154 发现多个子项的同名 id/name 时，按 id 组优先，再按 name 组查找。Rust 查找顺序已按该结果调整。

## B8 验收

CharacterData 声明位于 ../src/rust/core/src/dom/web_api/character_data.rs，是新的完整通用路径切片。Comment 继续使用既有 IDL 归档中的接口和原型描述符。测试覆盖 new Comment()、Document.createComment(data)、UTF-16 长度、data getter/setter、CharacterData/Node 实例关系及 comment 从父节点 textContent 排除。被 IDL 暴露但尚未登记到 Rust 行为路由的 Comment/CharacterData 其他方法仍是默认占位，不代表接口整体完成。


## B8 验收结果

- Rust 链接计划继续保持 Chromium 145 的 896 个接口/9560 个成员和 154 的 917 个接口/9888 个成员。两套环境都能在同一进程中使用。新增能力只改变 Comment/CharacterData 的调用目标和接收者标签，没有增删 IDL 成员或固定布局 ABI 字段。
- 对照工具 tools/compare_chrome.py 在 Chrome 145、154 上分别通过。它串行核对事件派发、Promise 与 queueMicrotask 顺序、动态集合和 Comment 结果。tools/environment/compare.py 分别核对 896/917 个 Window 接口的原型与属性描述符，全部相同。
- tools/verify.ps1 增量完成，6 个 CTest 通过，Rust core 100 项、IDL 11 项通过，生产 SDK 导出检查通过。3.15 与 3.15t 使用同一个 abi3t wheel，各自通过 74 项测试和 13 个子测试。
- Comment/CharacterData 新路径覆盖构造、Document.createComment、data/length、UTF-16 长度、跨 Realm 实例身份与跨文档收养。索引和字典异常顺序都有本机 Chrome fixture。
- 在同一 3.15 进程各跑 5 轮、每轮 2500 次 page.evaluate('1+1')，B2 基线与 B3–B8 构建的中位数均为 12.8 微秒，P95 中位数为 20.2 与 20.3 微秒。首个页面创建单次约 16.2 与 17.5 毫秒，私有内存 38.31 与 38.37 MiB，线程均为 22。进程 CPU 时钟分辨率不足以给出可信的单次 CPU 数值，因此不报告 CPU 改善。
- 第三方许可文件已复制到正式 `licenses/` 资产目录；wheel 打包只读取该目录，不依赖 legacy 归档。原始旧目录保留为只读参考。
- 当前 Comment data setter 更新值但尚未产生 CharacterData 类型的 MutationObserver 记录；CharacterData 的 appendData、deleteData、insertData、replaceData 等其他成员仍是默认占位。B8 验证的是 Rust-only 桥接模式，不代表 Comment/CharacterData 全接口完成。

## P0–P5 性能专项（已执行）

暂停 Web API 扩展。以 c2dc88b 及同机 nav64 为基线，固定 IDL 145/154、V8 和双 ABI，保留反射顺序、接收者与 Realm 隔离。

| 阶段 | 工作与验收 |
|---|---|
| P0 | 测量空白 Realm、HTTP、首次访问、重复导航与内存，定位安装开销 |
| P1 | Rust 链接期确定延迟资格，V8 按首次读取安装，验证继承、覆盖及描述符 |
| P2 | 评估同 Isolate 模板复用，避免共享 JS 对象 |
| P3 | 复核文档快照及资源调度，根据实测优化 |
| P4 | 检查重复导航和关闭后的内存及句柄 |
| P5 | 双 ABI 测试、双版本 Chrome、64 页配对复测，记录差距 |

### 实施及验收

- P0 采用临时原生插桩，154 连建三个 Realm，按墙钟时间记录。成员安装中位数由 21.84 降至 2.98 ms，Context 创建由 3.21 变为 3.65 ms。样本用于定位，未单独量化 GC 暂停。插桩已撤除。
- P1 Rust 链接器标记可延迟的构造器。捕获可变内建对象及原生路由所需的接口保持预装。按原顺序登记全局属性，首次访问沿真实继承链实例化。内部计划升级至 v2。
- P2 同一绑定实例在所属 Isolate 内复用 FunctionTemplate，后两次建 Realm 跳过约 0.45 ms 模板生成。各 Context 独立缓存构造器和原型，验证全局覆盖、描述符及跨 Realm 原型隔离。未引入 Snapshot。
- P3 复用只读空白文档快照，至多 1 KiB 的 HTML 直接解析，较大输入保留阻塞池。保留外部脚本请求顺序。未单独测量该阈值的收益。另用 3.15 同步夹具五进程中位数复测，空白导航 27.41 → 6.03 ms，导航后首次 typeof DOMRect 6.96 → 4.04 ms，HTTP 73.02 → 63.01 ms。首次访问包含调度等待，单页 HTTP 仍慢于旧框架。
- P4 每个 ABI 在同进程连续三次创建 Browser，各做 100 次空白导航，关闭后句柄和线程恢复初始值。另跑三次完整 64 页 HTTP，关闭 250 ms 后 3.15 为 151 句柄、24 线程，3.15t 为 147 句柄、23 线程，均高于初始 139/21，三轮稳定。私有内存分别为 51.5/54.3/65.6 和 172.1/177.5/174.7 MiB。仍需跟踪长时内存保留，不据此认定无泄漏。
- P5 增量 release 构建，Rust 9、原生 3、外部 SDK 2、Python 两种模式各 7 项通过，wheel 及依赖审计通过。本机 Chrome 145、154 分别对照 896、917 个接口，双 ABI 反射和导航、DOM、几何及事件夹具一致。

### 整页结果

运行 tools/bench_navigation.py，单 Browser、4 Profile、64 Page，独立本地服务，每页预热 2 次，正式 5 轮各 4 次。每进程核验 4224 个请求及 JS 结果。吞吐按总时长、P95 按 1280 次导航含结果读取、内存按五轮末私有内存中位数统计，最后取两个进程均值。优化前取留存基线，本轮与 旧运行时 按旧、新、新、旧交替。此页面含两个外部脚本，未覆盖遍历全部接口的负载。

| Python | 版本 | 建页 ms | 页/s | CPU ms/页 | P95 ms | 运行 MiB | 关闭 MiB |
|---|---|---:|---:|---:|---:|---:|---:|
|3.15|c2dc88b|28.19|191.12|77.87|516.72|1920.20|54.45|
|3.15|旧运行时|13.60|445.39|32.95|234.06|1005.78|57.99|
|3.15|P5|8.41|762.66|17.70|153.60|956.14|50.82|
|3.15t|c2dc88b|27.82|194.82|78.10|503.30|2039.65|167.08|
|3.15t|旧运行时|13.70|442.96|33.23|227.46|1072.20|130.99|
|3.15t|P5|8.59|766.25|17.50|161.80|989.28|158.18|

运行内存中位数低于 1100 MiB，首轮末仍达 1601–1715 MiB。3.15t 关闭后比同轮旧框架高 27.19 MiB。原始结果位于本机 build/runtime-ninja 下的 baseline-c2dc88b、nav64、p5-chrome、p4-http.log 及 python-verification.json。

## Trace 运行跟踪 T1–T8

T1–T8 已完成。跟踪配置按页独立，保留 V8 → C++ → Rust 的普通调用路径。默认关闭和普通绑定模式使用原有模板。只有显式选择深度模式的页面可能安装拦截器。关闭采集不会拆除已安装的拦截器。

| 阶段 | 目标与验收 | 进度 |
|---|---|---|
| T1 | 定义事件、类型化值快照、页面与 Realm 身份、配置及内部 ABI | 已完成 |
| T2 | 在统一 V8 入口观测 getter、setter、方法、构造器及同步异常，验证重入与终止 | 已完成 |
| T3 | Rust 按页过滤、限量缓冲、统计丢弃、批量导出及动态开关 | 已完成 |
| T4 | 同步与异步 Python API、配置继承、批量读取、显式回调及关闭交付 | 已完成 |
| T5 | 传递 ScriptOrigin，支持按实际脚本 URL 过滤和 evaluate 文件名，验证导航与延迟回调 | 已完成 |
| T6 | 独立的深度模式，验证 has、descriptor、动态属性、延迟安装、原型保真和模板成本 | 已完成，实例不可扩展操作有限制 |
| T7 | 聚合未实现成员、异常及调用来源，生成结构化报告 | 已完成 |
| T8 | 双 ABI、Chrome 145/154、生命周期及性能综合验收，单列深度探针开销 | 已完成 |

### T1–T5 实现与验证

公开入口和边界见[运行跟踪](../docs/TRACE.md)。T1–T5 验证时内部 Engine ABI 为 `0x4e520003`，T6 使用 `0x4e520004`，T7–T8 使用 `0x4e520005`。公开 SDK ABI 维持 16。

- T1–T2 在 V8 统一绑定回调上保留值摘要、异常、声明接口和实际接收者。构造器按返回对象或绑定后的实例取值。序列号按调用完成顺序分配。终止时跳过未完成调用。
- T3 在 Rust Session 内按页保存槽号和分离的值快照。过滤在预览前完成。默认内存模式批量读取时才编码 JSON。另可指定追加写入的 JSONL 路径。容量不足时可读出丢弃数。
- T4 同步与异步入口共享 TraceConfig。用户回调在读取或显式关闭时交付。已开始读取的请求保留接收人，关闭先中断 JS 并由 owner 收尾，用户回调在锁外执行。
- T5 为内联脚本、外部脚本和显式文件名设置 ScriptOrigin。按当前 V8 栈筛选来源，覆盖外链重定向、跨脚本调用、Promise、load 回调和连续导航。
- 复用 build/runtime-ninja 增量构建。Rust 10 项、原生 3 项、SDK 2 项通过。新 wheel 在 3.15 和 3.15t 各通过 11 项测试。Clippy、Ruff、wheel 和架构审计通过。开启 Trace 后两种解释器分别复用 P5 的 Chrome 145 和 154 本地采样，896 和 917 个接口反射及页面夹具一致。T8 完整验收见下文。

### Trace 性能复测

执行 `build/visit315/Scripts/python.exe tools/bench_trace.py --pairs 2`。P5 为本地保留的优化版 wheel。每种解释器按 P5、关闭、开启、过滤及逆序运行两组，每个模式四个独立进程。沿用上方 64 页负载，共核验 135168 个请求。开启模式每进程产生 11264 个页面事件，未丢弃。过滤仅匹配该负载未调用的 DOMRect 接口。

| Python | 模式 | 页/s | P95 ms | CPU ms/页 | 运行 MiB | getter ns/次 |
|---|---|---:|---:|---:|---:|---:|
|3.15|P5|774.75|156.63|17.35|891.72|390.43|
|3.15|关闭|778.51|160.06|17.45|1131.22|382.01|
|3.15|开启|777.41|154.99|18.08|1147.91|1376.79|
|3.15|过滤|768.96|161.92|17.69|1189.73|393.88|
|3.15t|P5|763.41|155.39|17.46|1005.89|422.40|
|3.15t|关闭|760.06|162.78|18.07|1262.08|413.73|
|3.15t|开启|762.29|165.60|18.04|1409.91|1333.00|
|3.15t|过滤|758.46|166.33|17.83|1313.37|430.58|

整页和 getter 采集均单独计时，不含导出。getter 每批 4096 次读取缓存的 Navigator 对象上的 hardwareConcurrency，预热 3 批，正式 16 批取中位数。开启后耗时约为关闭时的 3.60 倍和 3.22 倍。将内存事件的 JSON 编码移到读取阶段前，该项分别为 2096 和 2016 ns。批量导出到 Python 每条另需约 6.33 和 6.70 微秒。64 页批量读取总耗时为 78.22 和 89.78 ms。未计入文件输出或用户回调耗时。

关闭时吞吐相对 P5 在 1% 以内。运行内存中位数增加约 240 和 256 MiB，关闭后分别为 50.59 和 162.26 MiB，同轮 P5 为 49.65 和 159.66 MiB。外链脚本改为固定 URL、保留 no-store 后，关闭模式两进程运行内存均值分别为 949.61 和 1052.89 MiB。脚本来源的多样性与内存变化有关，尚未分解编译缓存与 GC 各自的影响。实验性的 ContextDisposedNotification 没有稳定改善，未采用。保留完整脚本 URL 以支持导航后再启用跟踪。

原始报告在本机 `build/runtime-ninja/trace-bench/summary.json`，验证记录在 `python-verification.json`、`pyo3-audit.json` 和 `trace-parity/`。基准使用 `trace-bench/base/verify-315` 和 `verify-315t` 下的 P5 环境及当前增量构建环境。

### T6 深度属性观测

- `TraceConfig(mode="deep")` 在 owner 打开 Session 后、提交首份文档前生效。Rust 根据模式、接口、操作及路由生成每个实例模板的探针掩码。C++ 只在命中的模板上添加具名和索引拦截器，保持构造器、原型和普通页面的模板路径。配置在导航中保留。单独调用 `page.set_trace(True)` 不会把普通页面升级为深度页面。
- 属性探针沿用有界快照和批量导出，标记 `route="property"`、`outcome="probe"`。用真实属性表检查存在性及自有描述符，只对自有数据属性预览值。遇到代理原型时不调用陷阱。定义、赋值和删除记录操作意图。属性回调交回 V8 继续执行，避免额外执行 JS。详见[观测语义和限制](../docs/TRACE.md#深度属性跟踪)。
- 限制已复现。给 DOMRect 实例安装探针后，`Reflect.preventExtensions(new DOMRect())` 返回 false。普通模式、未命中模板和 DOMRect.prototype 仍返回 true。涉及冻结、密封或不可扩展对象时使用普通页面复核。原型对象和 Symbol 键未挂探针。
- 复用 `build/runtime-ninja` 增量构建。Rust 10 项、原生 3 项、SDK 2 项通过，同一个 wheel 在 Python 3.15 和 3.15t 各通过 13 项。Clippy、Ruff、布局及 wheel 审计通过。原生用例直接验证 DOMMatrix 在存在性检查后仍是延迟属性、按 Realm 单独安装，覆盖跨 Realm 访问、GC、终止和恢复。
- 通过 `tools/compare_chrome.py --deep-fixture` 串行重新采集本机 Chrome 145.0.7632.162 和 154.0.8030.0。两套解释器分别验证关闭、bindings、deep，共 12 组匹配。覆盖 896 和 917 个接口的键序、描述符、原型和函数签名，另测全局构造器删除与恢复、实例遮蔽、动态属性、索引、getter 次数、文档和事件。对照脚本将反射工具绑定到局部变量，避免逐键读取 Window 上的全局函数导致缓冲溢出。全部 Trace 组校验零丢弃。

### T6 性能复测

复用 `build/runtime-ninja/trace-bench/t5` 下冻结的 T5 wheel。每进程一个 Browser、4 个 Profile、64 个 Page。每页预热 2 次，正式 5 轮，每轮 4 次导航。每进程校验 4224 次本地 HTTP 请求和页面结果。整页测试共 40 个独立进程、168960 次请求。

`tools/bench_trace.py --deep --pairs 1` 按 T5 关闭、T6 关闭、T5 bindings、T6 bindings、T6 deep 及逆序串行测量。另对前四组补测一对正反序，表中这四组各取 4 个进程均值。全部 deep 和单独验证的仅查询 deep 各取 2 个进程均值。P95 先按进程计算再平均。运行内存为各轮末私有内存中位数的进程均值。批量导出在导航计时结束后执行，不含文件和用户回调。

| Python | 模式 | 建页 ms | 页/s | CPU ms/页 | P95 ms | 运行 MiB | 关闭 MiB | 批量导出 ms |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| 3.15 | T5 关闭 | 8.74 | 764.90 | 17.91 | 155.93 | 1152.88 | 50.51 | — |
| 3.15 | T6 关闭 | 8.69 | 769.73 | 17.91 | 160.93 | 1189.31 | 50.51 | — |
| 3.15 | T5 bindings | 8.66 | 761.75 | 17.51 | 158.84 | 1173.15 | 57.00 | 79.73 |
| 3.15 | T6 bindings | 8.87 | 764.34 | 17.81 | 157.53 | 1162.90 | 57.75 | 79.80 |
| 3.15 | T6 deep 全部 | 8.86 | 591.18 | 23.53 | 189.69 | 1838.69 | 58.89 | 17563.47 |
| 3.15 | T6 deep 仅查询 | 9.50 | 728.30 | 18.72 | 154.20 | 1086.84 | 48.08 | 22.74 |
| 3.15t | T5 关闭 | 8.50 | 745.29 | 18.10 | 168.80 | 1332.74 | 162.90 | — |
| 3.15t | T6 关闭 | 8.63 | 750.66 | 18.15 | 170.35 | 1238.53 | 162.80 | — |
| 3.15t | T5 bindings | 8.76 | 735.82 | 18.25 | 163.03 | 1261.69 | 169.55 | 92.06 |
| 3.15t | T6 bindings | 8.71 | 745.38 | 18.36 | 166.30 | 1323.96 | 170.90 | 93.24 |
| 3.15t | T6 deep 全部 | 9.04 | 574.73 | 24.20 | 201.36 | 2029.79 | 130.35 | 19836.53 |
| 3.15t | T6 deep 仅查询 | 9.33 | 703.07 | 19.42 | 168.17 | 1295.71 | 174.13 | 26.24 |

- 相对 T5 同模式，3.15、3.15t 关闭时吞吐变化为 +0.63% 和 +0.72%，普通绑定跟踪为 +0.34% 和 +1.30%。P95 变化依次为 +3.21% 和 +0.92%、-0.82% 和 +2.01%。样本有限，不能据此保证所有负载零回退。
- deep 全量相对 T6 bindings 的吞吐变化为 -22.65% 和 -22.89%，单页 CPU 变化为 +32.12% 和 +31.81%。页面在全局变量上循环累加 1000 次，普通绑定每进程 11264 条，deep 全量 2835712 条。为保留整批，只有全量 deep 基准把每页上限提高到 65536 条。只选 `events=["has", "descriptor"]` 后每进程 2816 条。各组均无丢弃。
- 高频操作单位为纳秒，计时不含批量导出。每批 2048 次 getter、存在性或自有描述符查询，动态操作每批 512 组，每组包含定义、写入、读取和删除。每进程预热 3 批后取 16 批中位数。

| Python | 模式 | getter | DOMRect 存在性 | 自有描述符 | 动态操作 | Window 存在性 | 自有描述符 | 动态操作 |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| 3.15 | T6 关闭 | 425 | 54 | 82 | 817 | 56 | 247 | 2510 |
| 3.15 | T6 bindings | 1314 | 106 | 81 | 783 | 62 | 230 | 2412 |
| 3.15 | T6 deep 全部 | 1726 | 1374 | 1539 | 8940 | 1528 | 1762 | 11823 |
| 3.15t | T6 关闭 | 485 | 123 | 159 | 1101 | 132 | 306 | 2635 |
| 3.15t | T6 bindings | 1339 | 117 | 150 | 1054 | 122 | 305 | 2606 |
| 3.15t | T6 deep 全部 | 1679 | 1375 | 1577 | 8593 | 1599 | 1764 | 11519 |

独立单页补测每批读取 4096 次 Navigator.hardwareConcurrency，预热 3 批、正式 16 批，各 4 个进程。初版 deep 接入使普通绑定 getter 变慢约 2%–4%。改为短字符串共用栈内空间、原生接收者直接读取已有包装器身份、按事件种类分别存放参数和键名后，普通绑定从同轮 T5 的 1274 / 1284 ns 降到 1200 / 1203 ns。关闭时从 365 / 366 ns 变为 371 / 372 ns。两组数字按 3.15、3.15t 排列。

本机记录位于 `build/runtime-ninja/`，包括 `t6-build.log`、`python-verification.json`、`pyo3-audit.json`、`t6-parity/`、`trace-bench/deep/`、`trace-bench/t6-ordinary/`、`t6-scope.json` 和 `t6-getter.json`。

### T7 结构化报告

同步和异步 Page 均提供 [trace_report](../docs/TRACE.md#先看报告再读明细)。[Rust 汇总器](../src/rust/bindings/src/trace/report.rs)在 owner 上按需扫描尚未读取的本页记录。它按 Realm、文档代次、脚本、声明接口、成员、操作、路由和结果类别分组，按次数降序及首条记录顺序返回。每组保留一个原始样本。默认最多显示 50 组，`limit=0` 只返回统计，`limit=None` 返回全部组。采集路径没有常驻聚合表。

- `total` 为保留数，`dropped` 单列。未实现、同步异常和探针只统计保留事件。未实现成员同步抛错可同时计入前两项。拒绝 Promise 不计为同步抛错，`throw null` 计入异常。修复无 `new` 调用构造器被误归为占位实现的问题，过滤与报告采用相同路径。
- 报告不消费记录、不刷新 JSONL、不派发回调，不影响 Profile 的占位命中统计。报告样本沿用原始事件的脱敏与截断规则。深度属性探针沿原型遇到 TypedArray 时保守返回未知，避免把越界索引误判为存在。
- 控制命令复用 Engine 的同步 sink，Host 在调用内复制必要文本。Rust 随即释放临时 JSON，成功读取后释放记录数组、暂存的文件编码缓冲和最后一个脚本名。探针掩码仍由当前 Session 持有。

### T8 综合验收

- 复用 `build/runtime-ninja`，通过 Rust 10 项、原生 3 项、SDK 2 项。3.15 和 3.15t 使用同一 wheel，各通过 Python 全量 14 项，分别保持 GIL 开启和关闭。Clippy、Ruff、源码布局、依赖图、wheel 与 SDK 一致性审计均通过。
- `tools/compare_chrome.py --deep-fixture` 串行采集本机 Chrome 145.0.7632.162、154.0.8030.0。关闭、普通绑定、深度探针三种模式与两套解释器交叉运行，12 组均匹配。覆盖 896 和 917 个接口反射、延迟安装、动态属性、导航、事件和文档夹具。开启跟踪的 8 组另以原始批次核对报告总数、分组计数、脚本来源、同步异常、未实现调用和探针数量，无丢弃。
- 每个解释器预热 1 轮，再交替使用 145、154 各场景共 5 轮。每个解释器覆盖 60 个页面、30 次关闭后独占重开文件、130 个弱引用释放。每组 3775 行 JSONL、3765 次回调，差额为特意触发的 10 次内存超容。覆盖多代文档、迟到资源、终止恢复、取消排队报告、回调重入和并发关闭。各轮收尾时均为 26 线程、181 句柄，3.15、3.15t 私有内存分别为 44.20–46.48 和 88.36–91.73 MiB。
- 另测打开 8 页，每页记录并读取 32768 次 Navigator.language，丢弃 Python 批次后保持页面打开。每个解释器以 T6、新版、新版、T6 顺序各跑 4 个独立进程。相对预热空缓冲，读完后额外私有内存在 3.15 从 193.80 降至 15.04 MiB，在 3.15t 从 234.43 降至 44.42 MiB。该测量包含 Python 和系统分配器保留的内存。

### T8 整页和跟踪成本

`tools/bench_trace.py --acceptance --pairs 1` 使用冻结的 T6 环境与当前 wheel。每种模式各测正序和逆序两个独立进程，单进程 1 个 Browser、4 个 Profile、64 个页面。每页预热 2 次，正式测 5 轮，每轮每页导航 4 次。24 个进程校验 101376 次本地 HTTP 请求及页面计算结果。表内各指标取两次进程结果的均值，运行私有内存为每个进程各轮末的中位数。报告和批量读取分别计时，均在导航计时后进行，未启用文件输出和用户回调。

| Python | 模式 | 建页 ms/页 | 页/s | CPU ms/页 | P95 ms | 运行 MiB | 关闭后 MiB |
|---|---|---:|---:|---:|---:|---:|---:|
| 3.15 | T6 关闭 | 8.61 | 703.45 | 17.86 | 200.52 | 1036.71 | 51.01 |
| 3.15 | 关闭 | 8.72 | 766.13 | 17.70 | 164.85 | 1149.43 | 48.75 |
| 3.15 | T6 bindings | 8.86 | 762.30 | 17.70 | 154.24 | 1228.61 | 56.26 |
| 3.15 | bindings | 8.74 | 754.89 | 17.64 | 155.17 | 1148.87 | 62.79 |
| 3.15 | deep 全部 | 8.72 | 582.78 | 24.13 | 190.88 | 1830.19 | 63.28 |
| 3.15 | deep 仅查询 | 9.45 | 723.56 | 19.06 | 154.66 | 1072.79 | 55.95 |
| 3.15t | T6 关闭 | 9.17 | 754.81 | 18.68 | 168.21 | 1335.81 | 164.55 |
| 3.15t | 关闭 | 8.59 | 754.22 | 18.46 | 157.79 | 1247.08 | 160.61 |
| 3.15t | T6 bindings | 8.68 | 748.78 | 18.06 | 166.89 | 1290.13 | 163.18 |
| 3.15t | bindings | 8.97 | 752.91 | 18.12 | 166.37 | 1340.83 | 179.56 |
| 3.15t | deep 全部 | 8.75 | 579.29 | 24.31 | 194.88 | 1938.23 | 177.09 |
| 3.15t | deep 仅查询 | 9.41 | 709.29 | 19.37 | 168.82 | 1176.69 | 158.42 |

3.15 的 T6 关闭模式首次进程只有 655.0 页/s，第二轮 370.8 页/s，原始结果保留在表内。额外交替测 8 个进程，每版 4 次，T6 与新版分别为 765.35 和 763.99 页/s，每页 CPU 17.80 和 17.79 ms。没有证据支持关闭模式有明显提速。普通绑定相对 T6 的吞吐变化分别为 −0.97% 和 +0.55%。

| 当前模式 | 每进程记录 | 分组 | 3.15 报告 / 读取 ms | 3.15t 报告 / 读取 ms |
|---|---:|---:|---:|---:|
| bindings | 11264 | 9856 | 84.81 / 78.54 | 98.11 / 88.23 |
| deep 全部 | 2835712 | 21120 | 425.59 / 17594.20 | 453.12 / 19987.63 |
| deep 仅 has、descriptor | 2816 | 2816 | 27.33 / 24.10 | 30.69 / 27.23 |

各页先取 `limit=None` 的报告，再读原始批次，校验两者计数一致且丢弃为零。仅全量 deep 设为每页 65536 条。全量 deep 每页循环读写全局变量 1000 次，吞吐相对 bindings 下降 22.80% 和 23.06%。仅查询时下降 4.15% 和 5.79%。记录高度重复时报告可显著减少跨语言传递和 Python 对象创建。分组接近记录数时，报告比读取原始批次略慢。

单独测量缓存 Navigator 对象的属性读取，关闭、bindings、deep 下 3.15 分别约 421、1328、1664 ns，3.15t 分别约 481、1365、1685 ns。整页负载下的吞吐差异不能代替高频调用成本。T6 的实例冻结限制仍适用。

验证记录位于本机 `build/runtime-ninja/` 下的 `t8/`、`python-verification.json`、`pyo3-audit.json` 和 `trace-bench/acceptance/`。复测入口为 `build.ps1 -BuildDirectory build/runtime-ninja -Wheel`、`tools/verify_python.py`、`tools/compare_chrome.py` 与 `tools/bench_trace.py`。
