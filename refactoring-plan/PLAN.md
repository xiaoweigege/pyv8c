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

运行 tools/bench_navigation.py，单 Browser、4 Profile、64 Page，独立本地服务，每页预热 2 次，正式 5 轮各 4 次。每进程核验 4224 个请求及 JS 结果。吞吐按总时长、P95 按 1280 次导航含结果读取、内存按五轮末私有内存中位数统计，最后取两个进程均值。优化前取留存基线，本轮与 src_old 按旧、新、新、旧交替。此页面含两个外部脚本，未覆盖遍历全部接口的负载。

| Python | 版本 | 建页 ms | 页/s | CPU ms/页 | P95 ms | 运行 MiB | 关闭 MiB |
|---|---|---:|---:|---:|---:|---:|---:|
|3.15|c2dc88b|28.19|191.12|77.87|516.72|1920.20|54.45|
|3.15|src_old|13.60|445.39|32.95|234.06|1005.78|57.99|
|3.15|P5|8.41|762.66|17.70|153.60|956.14|50.82|
|3.15t|c2dc88b|27.82|194.82|78.10|503.30|2039.65|167.08|
|3.15t|src_old|13.70|442.96|33.23|227.46|1072.20|130.99|
|3.15t|P5|8.59|766.25|17.50|161.80|989.28|158.18|

运行内存中位数低于 1100 MiB，首轮末仍达 1601–1715 MiB。3.15t 关闭后比同轮旧框架高 27.19 MiB。原始结果位于本机 build/runtime-ninja 下的 baseline-c2dc88b、nav64、p5-chrome、p4-http.log 及 python-verification.json。
