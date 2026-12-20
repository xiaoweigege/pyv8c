# 原生 ABI 契约

## 版本与定义位置

`src/abi/` 是统一 SDK 的头文件目录。外部客户端使用 `host_abi.h` 的 `nr_*` 接口，`pyv8c_*` 是库内 Rust 和 C++ 的桥接符号；`src/rust/core/src/abi/` 是 Rust 导出适配层和边界测试。领域状态及算法仍由 `runtime/`、`dom/`、`loading/`、`navigation/` 与 `scheduler/` 持有，abi/sdk 负责公开控制端、命令准备和引擎会话，其余 ABI 模块负责边界转换和校验。两边的同名文件是声明与实现，不是重复实现。

当前 Runtime ABI 为 **v4**，DOM ABI 为 **v16**，Scheduler ABI 为 **v4**，Resource ABI 为 **v11**，Execution ABI 为 **v8**，Host Action ABI 为 **v11**。每个 ABI 版本在 C++ 头文件中由 `static_assert` 锁定；`tools/check_layout.py` 对照 C++ 与 Rust 版本常量，Host ABI 同样核对 Rust SDK 常量。跨语言结构的 size、alignment 和关键字段 offset 在两边分别做编译期断言，Rust ABI 测试再覆盖公开布局和值。host-client 的 build.rs 从 `host_abi.h`、`runtime_abi.h` 生成 Host 版本和 Status 枚举。

| 协议 | C++ 声明 | Rust 定义/适配 |
| --- | --- | --- |
| Runtime | [runtime_abi.h](../src/abi/runtime_abi.h) | [src/abi/runtime.rs](../src/rust/core/src/abi/runtime.rs) |
| 生命周期 | [lifecycle_abi.h](../src/abi/lifecycle_abi.h) | [runtime/lifecycle.rs](../src/rust/core/src/runtime/lifecycle.rs)、[src/abi/lifecycle.rs](../src/rust/core/src/abi/lifecycle.rs) |
| 操作票据 | [operation_abi.h](../src/abi/operation_abi.h) | [scheduler/operations.rs](../src/rust/core/src/scheduler/operations.rs)、[src/abi/operations.rs](../src/rust/core/src/abi/operations.rs) |
| 执行命令 | [execution_abi.h](../src/abi/execution_abi.h) | [src/abi/execution.rs](../src/rust/core/src/abi/execution.rs)、[runtime/dispatch.rs](../src/rust/core/src/runtime/dispatch.rs) |
| 事件动作（随 Host Action 版本） | [event_abi.h](../src/abi/event_abi.h) | [ABI 适配](../src/rust/core/src/abi/events.rs)、[事件路径](../src/rust/core/src/events/dispatch.rs) |
| 导航动作（随 Execution v8 与 Host Action 配套构建） | [navigation_abi.h](../src/abi/navigation_abi.h) | [ABI 适配](../src/rust/core/src/abi/navigation.rs)、[浏览上下文树](../src/rust/core/src/navigation/mod.rs) |
| 引擎动作 | [host_action_abi.h](../src/abi/host_action_abi.h) | [ABI 适配](../src/rust/core/src/abi/host_actions.rs)、[任务校验](../src/rust/core/src/runtime/host_actions.rs)、[文档决策](../src/rust/core/src/loading/mod.rs) |
| 资源端口 | [resource_abi.h](../src/abi/resource_abi.h) | [resources/mod.rs](../src/rust/core/src/resources/mod.rs)、[src/abi/resources.rs](../src/rust/core/src/abi/resources.rs) |
| 调度端口 | [scheduler_abi.h](../src/abi/scheduler_abi.h) | [scheduler/mod.rs](../src/rust/core/src/scheduler/mod.rs)、[src/abi/scheduler.rs](../src/rust/core/src/abi/scheduler.rs) |
| DOM | [dom_abi.h](../src/abi/dom_abi.h) | [src/abi/dom.rs](../src/rust/core/src/abi/dom.rs) |
| 共享状态码 | runtime_abi.h | [error.rs](../src/rust/core/src/error.rs) |
| Agent v3 | [agent_abi.h](../src/abi/agent_abi.h) | [agents.rs](../src/rust/core/src/abi/agents.rs)、[领域身份](../src/rust/core/src/runtime/agents.rs) |
| Host v16（Python 外层） | [host_abi.h](../src/abi/host_abi.h) | Rust [SDK](../src/rust/core/src/abi/sdk/)；复用 Rust 原票据 |

V8Platform 初始化前由 [ValidateRuntimeAbi](../src/cpp/embedder/abi_validation.cpp) 检查 Agent/Runtime/DOM/Scheduler/Resource/Execution/Host Action 版本，并通过 `pyv8c_dom_abi_info()` 比较 DOM Text/Request/Reply 大小。生命周期和操作票据结构目前依靠版本、双侧静态/单元布局检查核对，没有独立的启动时结构大小查询接口。

更改结构、判别值或函数契约时，必须同步协议声明、Rust 镜像、检查项和相应版本，不隐式读取旧协议。

## 操作结算与资源视图

- [操作表](../src/rust/core/src/scheduler/operations.rs)维护截止时间索引和终态通知。进入终态时移除截止时间并记录操作编号。晚登记的等待者也可领取尚未消费的终态结果。
- [Runtime](../src/rust/core/src/runtime/state/operations.rs) 在状态锁内领取结果及关联的资源任务，释放锁后再通知和清理。文档替换或关闭时重新校验所属对象。普通调用只处理到期和已完成的操作。
- [资源视图](../src/rust/core/src/resources/view.rs) 允许零长度空指针。非空数据须对齐、长度可表示且在借用期间可读。调用方保证分配有效，异步使用前须复制或取得独立所有权。

## Windows x64 布局

| 类型 | 字节数 | 说明 |
| --- | --- | --- |
| CounterStats（仅测试） | 24 | counter 探针的 created/released/live，不是全部浏览器对象统计 |
| ObjectHandle | 16 | runtime、id |
| DocumentToken | 40 | page、document、generation |
| ObjectInfo | 56 | 对象、父级、代次、Realm、kind、reserved |
| LifecycleStats | 64 | 生命周期对象的累计创建/关闭和活动分类计数 |
| OperationHandle | 16 | Runtime 与操作 ID；不同于生命周期 ObjectHandle |
| OperationOptions | 88 | 目标、可选文档、期限、借用 UTF-8 label、kind/flags |
| OperationInfo | 96 | 操作元数据、不可覆盖的状态、取消原因和 error |
| OperationReply | 128 | Info、DLL 所有的 data/label buffer |
| OperationStats | 32 | submitted/pending/terminal/consumed |
| DispatchHandles | 16 | 分别拥有的 opaque port/waiter 指针 |
| SchedulerStats | 40 | posted/delivered/discarded/queued/waiters |
| EvaluationHandles | 32 | 原操作句柄、命令端口与 waiter |
| EvaluationView | 64 | owner executor 借用的操作、Realm、期限、脚本文本、控制信号及 Script/Callback 类型 |
| ResourceBytes / ResourceHeader | 16 / 32 | 借用字节 view / 请求头 view |
| ResourceRequestView | 112 | url、method、headers、body、initiator、redirect、credentials、mode、hook_id、hook |
| ResourceProviderCallbacks | 40 | context、start、cancel、release、close |
| ResourceLoadReply | 32 | OperationHandle 与 DispatchHandles |
| ResourceStats | 56 | 请求、释放、失败计数及最近错误 |
| DomText | 16 | UTF-16 指针与长度 |
| DomRequest | 64 | 内部 DOM 原语 |
| WebArgument | 32 | 通用 Web API 的单个参数，按签名顺序排列 |
| DomReply | 48 | 内部原语的节点/标量、文本、ID 数组 |
| WebItem | 24 | 同步返回视图：标签、计数、数值位或节点 ID、UTF-16 指针 |
| DomAbiInfo | 16 | 版本及 DOM 结构大小 |

对象类型值为 Browser=1、Profile=2、Page=3、Document=4。DOM 操作当前为 1–14、16–18、21、24–31、34，节点属性为 0–11，具体值以头文件和镜像测试为准；C++ binding 内部 callback ID 不是这些 C ABI 操作号。

## 状态码

| 值 | 名称 | 含义 |
| --- | --- | --- |
| 0 | Ok | 成功 |
| 1 | InvalidArgument | 空输出、错误父级类型、非法绑定等 |
| 2 | Overflow | 数值、ID 或文档代次溢出 |
| 3 | WrongThread | 非 Runtime owner 调用 |
| 4 | Closed | 已关闭 Runtime 或已移除生命周期对象 |
| 5 | UnknownObject | 未知、零值或其他 Runtime 的对象句柄 |
| 6 | InvalidCharacter | DOM 名称校验错误 |
| 7 | HierarchyRequest | 当前 DOM 层级约束错误 |
| 8 | NotFound | DOM 关系中未找到目标 |
| 9 | Syntax | 当前查询器语法校验错误，不代表完整 CSS 语法支持 |
| 10 | NotSupported | 当前切片明确不支持的操作 |
| 11 | StaleDocument | Page 存活，但文档 ID 或代次不是当前值 |
| 12 | Pending | 操作尚未终结，不能消费 |
| 13 | AlreadySettled | 操作已经终结，拒绝再次完成或取消 |
| 14 | TimedOut | 提交或交付时预算已到期 |
| 15 | ProviderFailure | 外部任务清理或 provider 关闭失败，诊断保留原始错误 |
| 255 | Panic | 边界捕获 panic 或状态锁异常 |

对象状态校验有顺序：未知/关闭对象先于活对象的类型检查。已移除对象句柄的重复 close 幂等；当前活动 Document 不允许独立关闭，由 Page 替换或父级关闭控制生命周期。操作的二次完成/取消返回 AlreadySettled，已消费操作返回 Closed，不能套用对象 close 的幂等返回值。

## 生命周期接口

`ObjectHandle={runtime,id}`，生命周期 ID 在 Runtime 内单调分配。活动记录删除后，已分配范围内的缺失 ID 识别为 Closed，不保存逐对象墓碑。`DocumentToken={page,document,generation}`；新 Page 的初始文档代次为 1。

- browser/profile/page 的创建分别有显式 C 入口，验证父级类型；不使用通用数字 opcode 创建对象。
- `pyv8c_page_document()` 返回当前票据；`pyv8c_page_replace_document()` 校验预期票据后切换到新文档和下一代次。该操作不执行网络请求或 HTML 解析。
- `pyv8c_document_validate()` 校验 Page、Runtime、Document 和代次；绑定/解绑 Realm 也由 Rust 校验，当前一个文档只绑定一个 Realm。
- `pyv8c_object_close()` 关闭 Browser/Profile/Page 及其子项，`pyv8c_object_info()` 查询活记录。`pyv8c_lifecycle_stats()` 在 Runtime close 后仍可读取，但 Runtime destroy 后不可调用。
- 生命周期 C ABI 失败不改写输出。C++ Host 在 Rust 状态切换后还执行 Context/DOM 清理；后续清理失败不等于状态已回滚。

生命周期 Document ID 与 DOM 文档 Node ID 属于不同表：前者保存提交身份，后者保存节点树。两者当前经 Realm 关联，不能混用数值 ID。

## 操作票据与消费

`OperationHandle={runtime,id}` 使用独立的操作 ID 表。Options 的 kind 目前为 Embedder=1、Resource=2，只标记类别，不会自动执行 evaluate 或网络请求。flags 的 bit 0 表示文档绑定，其余位拒绝；未绑定时 document 必须全零，绑定时 token.page 必须等于目标。目标可为 Browser/Profile/Page，不能为活动 Document。

deadline_ns 是从该 Runtime 创建起计算的单调纳秒，0 表示无限期；先读取 `pyv8c_operation_now_ns()` 再计算预算，不使用墙钟、JS 时间或其他 Runtime 的时间域。到期条件为 now >= deadline，不能在重试时延长期限。任务泵等待时按最近 pending deadline 唤醒；没有后台计时线程。poll、finish、cancel、take、生命周期协调和显式 sweep 也观察到期。每次 Runtime 入口结束会结算已登记 waiter，纯操作统计不显式 sweep 未登记票据。

唯一状态转换为 Pending=0 → Completed=1 / Failed=2 / Cancelled=3。Finish 的 error=0 表示业务完成，非零表示业务失败并保留该 error；函数返回 0 表示完成已被接受，不等于业务成功。显式取消仍 Pending 的操作后，后续完成不能覆盖它。操作完成与取消均不回滚 JS 副作用。

取消原因固定为 None=0、Explicit=1、OwnerClosed=2、DocumentReplaced=3、Deadline=4、RuntimeClosed=5。显式取消的 info.error 为 0，也必须按 state=Cancelled 处理。若观察时期限已到，先形成 Deadline 取消，其次检查 owner 和文档范围。

完成和交付分开：Info 可报告不可变的已完成终态，Take 仍会检查期限及目标/文档有效性。过期的已完成/失败结果被丢弃，返回 TimedOut/Closed/StaleDocument，不伪造成功，也不把既有终态改成另一个终态。取消结果只携带元数据和标签，不交付旧 payload。

Take 返回 Pending 时不消费；终态 Take 移除记录，即使因过期返回错误，也已释放数据、输出保持不变，不能重试取得旧结果。提交后未消费的终态由调用者负责收取；统计满足 submitted = pending + terminal + consumed，不保留逐票据墓碑。

Runtime close 取消 Pending，保留可收取终态；info/take/stats/now 在原始 Runtime close 后、destroy 前可调用。已 Watch 的操作在 owner 入口结束时由协调层消费并通知 waiter，V8Runtime 销毁前通知未完成操作；未 Watch 的票据维持原手动 Take 契约。原票据 API 仍限 owner，后台线程使用端口 API。

## 内存与线程

Runtime 指针是 DLL 所有的 opaque pointer，必须保持存活且不得与销毁并发。所有非空输入/输出指针须满足对齐、存储长度和有效性契约；owner 校验不会使悬空指针或并发 destroy 变得安全。正常 Host 先 close，再 destroy，之后不得再次使用该指针。

生命周期输入按值复制，输出存储由调用者提供。DOM 的 `first/second` 为调用期间借用的 UTF-16 view；长度为零时允许空指针。非空输出 buffer 属于 Rust 核心，必须由 `pyv8c_dom_reply_free()` 回收，不跨 CRT/分配器释放。

OperationOptions 的 label 是借用的 UTF-8 bytes，提交时复制；Finish 的 payload 是普通二进制 bytes，首次接受完成时复制。Take 返回的 data/label 属于 DLL，没有结尾 NUL 保证，必须使用长度和 `pyv8c_operation_reply_free()`；不得复制所有权或覆盖尚未释放的 reply。释放函数不需要 Runtime 指针，清空该 reply 结构，不能与其他访问并发。

pyv8c_dom_observe 同步借用 DomText 数组，Rust 在登记前复制过滤条件。未传 attributeFilter 与传入空序列不同：后者不匹配任何属性。

Observer 的 TakeObserverRecords 结果还持有显式节点 pin：先释放相应 Node ID，再释放 buffer。C++ `WebSession::Reply` 管理这两步；单独释放 buffer 不会释放节点 pin。DOM 节点统计、生命周期统计和 counter 统计是不同集合，不可互相替代。

Rust 状态操作固定 owner，锁内不调用 JS/Python 或等待外部 I/O。跨线程端口只操作独立 Inbox，owner 等待在 Runtime 状态锁外；关闭接受投递和清空队列使用同一 Inbox 锁。panic 转状态码不涵盖内存越界、无效指针、OOM/abort 或外部违规使用 V8；C++ close 的 bool/析构契约也不能描述为已实现的 Python 异常协议。

## 当前待收敛项

通过 pyv8c_web_call 传递接收者 ID、可信操作编号、WebArgument 数组及长度。每个参数由标签、标量、UTF-16 视图组成；未使用的载荷置零。Missing 与 Null 分开，Boolean 只接受 0/1，Node 必须非零，UnsignedLong 限 u32。转换在 V8 线程按签名从左到右执行，JS 多余实参不转换；Rust 严格检查传输长度、标签和数值后生成带参数的 WebOperation。视图仅在同步调用内有效，不保留 JS 或 C++ 地址。

普通同步成员由 Rust 校验 WebResult，释放状态锁后通过 WebReturn 同步交付一棵树。标量使用栈上单项，复合结果按前序排列 WebItem。数组的 count 是元素数，对象是字段数（每组为字符串键、值），字符串是 UTF-16 码元数。数字以 f64 位模式传递，节点用非零 ID。根深度为 0，超过 64 拒绝编码。C++ 必须恰好消费一个完整结果，截断、尾随项、转换失败均不能作为成功返回。

返回视图和文本始终由 Rust 持有，仅在回调内借用。C++ 创建 V8 值后不保存指针，不跨 DLL 释放；失败也由 Rust 自动回收。内部原语的 DomReply 仍走原释放入口。

内部 DOM 原语仍使用 DomRequest，不再用其 number 或 related 传递通用成员参数；面向 JS 的反射属性已经改用 WebOperation/WebResult。Node ID 和 wrapper store 的跨 Session 规则尚未统一。内部 callback 使用 BindingOp；完整 Web IDL 异常映射、自动生成 ABI 镜像、通用 JS 异步对象结果、完整 Agent/旧 Realm 微任务规则尚未实现。HTTP(S) 与 WS/WSS 传输已接入资源端口。

## 内部状态与测试边界

独立原生对象沿用 RetainObject 和 ReleaseObject，不持有 DOM 根。Fetch 在 owner 上通过 `pyv8c_response_create` 登记响应，返回的 ID 必须同步包装。包装器登记失败由 PinGuard 释放已取得的引用。最后一个引用释放后对象 ID 失效。普通属性经 `pyv8c_web_call` 读取。首次 `pyv8c_response_take` 将正文转移到 `OperationReply`，由 `ScopedOperationReply` 释放。空正文也会被消费，重复消费返回 AlreadySettled。

`runtime/State` 的字段不对其他模块开放。文档替换、对象关闭和 Runtime 关闭经过协调方法并结算操作票据。领域错误位于 `src/error.rs`，领域层不依赖 FFI 模块。

操作记录通过类型化 `Outcome` 保存 Pending、Completed、Failed 或 Cancelled，仅在输出时投影为 `OperationInfo`，文档票据只存一份。

DOM v16：WebItem 的 Native 标签携带非零对象 ID，区别于普通 Object 字段树和 Node。节点与其他原生对象共享 Runtime 内单调分配的 ID。RetainObject（3）返回创建 Realm 和生成的 IDL Receiver 编号；ObjectRegistry 在该 Realm 的模板上创建包装器，同一会话内按 ID 复用。创建失败由 PinGuard 回滚，成功后由 V8 弱回调或会话关闭执行 ReleaseObject（4）。集合持有独立引用计数，每个引用保活根节点；最后一次释放删除双向索引，再归还根节点引用。过期集合 ID 不能用于释放根节点。DOMImplementation 持有创建 Realm 标识，不保活来源文档。

`pyv8c_dom_call` 同步借用 WebHost。树、属性和脚本变更要求有效的宿主表。Rust 在锁内生成变更结果和 MutationObserver 投递记录，解锁后安排微任务、协调帧、准备脚本和处理 iframe 属性。帧与脚本候选仅在 Rust 内部消费。观察者登记时记录对象和回调各自的 Realm，任一退役时由 Rust 取出需要释放的 ID。

DomOperation 中用于 JS 普通成员的旧编号 5、6、21、24、26、30 已停止使用；对应的 Node 属性、文本属性、简单 Document 状态和脚本文本成员现在由 `pyv8c_web_call` 的类型化 WebOperation/WebResult 承载。DomOperation 保留给跨组件内部原语（例如 31 DetachNode、资源/脚本状态读取、观察者操作）；空洞编号保持保留，不复用。解析、解析游标推进及 URL 解析为 Rust 内部操作。内部 ABI 字符串与 ID 列表随 `DomReply` 释放。

counter/add/stats 声明位于 `src/abi/probe_abi.h`，由 `test-probes` feature 控制。`CounterStats` 的 24 字节布局是测试契约，正式构建不导出这些探针。

## Scheduler v3：投递、等待和关闭

`pyv8c_operation_watch()` 限 owner 调用，每个操作只登记一次，返回独立 port 和 waiter。登记后 waiter 是唯一结果消费者，原 `operation_take()` 拒绝并返回 InvalidArgument；重复登记返回 AlreadySettled。已终结的未消费操作也可登记，交付时仍校验期限与文档范围。若旧结果被抑制，waiter 返回 StaleDocument/Closed/TimedOut，输出不变。

端口可跨线程并发调用，`port_finish()` 在返回前复制输入 bytes，`port_cancel()` 投递取消任务。入队不等于完成；owner 出队时沿用 OperationStore 校验。终态交付将端口置为不可用并移除该操作的剩余排队消息，后续投递返回 AlreadySettled；Runtime 关闭后优先返回 Closed。来源取自操作的类型化 kind，不由后台线程指定或伪造。

`runtime_run_one()` 限 owner，输出 TaskRun 的值为 Idle=0、Executed=1、Deadline=2、CloseRequested=3。C++ `V8Runtime::RunOneTask()` 只能在 Run 外调用，避免嵌套任务泵。队列中保存普通结果或脚本文本和身份，不保存 V8/Python 对象。两类来源轮转，各自 FIFO；脚本任务的 executor 由 owner 在此次任务泵调用中提供。完整页面任务源调度仍留给后续阶段。

owner 向 mailbox 提交结果是本协议的**交付边界**：在该点消费票据并校验期限/文档，随后 waiter 保存不可变的普通数据结果。已经交付的结果不会因之后导航或关闭被追溯覆盖。waiter_take 本身只等待及单次收取，不再次访问 Runtime；多个等待线程中一个取得结果，其余被唤醒并返回 Closed。正 timeout 的 Pending owner 等待返回 InvalidArgument，零 timeout 查询返回 Pending。非 owner 等待到期也返回 Pending，不取消底层操作。

关闭先原子拒绝新投递并清空队列，再通过原 OperationStore 结算 Pending、消费并通知 waiter，最后释放 Runtime。直接 destroy 也执行该兜底，不能留下永久 Pending waiter。两个 endpoint 各自持有共享数据，可晚于 Host 销毁；它们的 destroy 允许在任意线程执行，但须保证无重叠调用。reply 缓冲区仍使用统一的 operation_reply_free，不新增分配器协议。

统计满足 `posted = delivered + discarded + queued`。delivered 指从队列取出，不表示业务成功；discarded 包括终态清理和关闭丢弃。waiters 是 Runtime 内仍待交付的登记数，不是调用者仍持有的 endpoint 数。当前队列无容量上限，没有持久化或生产级背压；这些不由本批测试隐含保证。

## Resource v11：提供器契约

Browser 控制端通过 `pyv8c_http_executor_create` 取得惰性执行器，再通过 `pyv8c_http_session_create` 为 Profile 创建不含 V8 指针的共享网络会话。建页时通过 `pyv8c_http_session_attach` 为执行组的本地 Profile 绑定共享 Rust 会话。首次请求在 Runtime 状态锁外初始化客户端，复用 Cookie、缓存和预检许可。各 Profile 共用 Browser 的惰性 Tokio 执行器。任务、取消、端口和 waiter 仍属于发起组。所有组退出后释放 Profile 的会话，最后由控制端释放执行器。独立 V8Runtime 仍可用 `pyv8c_http_configure` 显式配置自身网络。

内置 HTTP 与全局回调 provider 互斥。owner 通过 `pyv8c_http_configure` 为活动 Profile 固定一次配置。重复配置返回 AlreadySettled。未配置的分区返回 NotSupported。Page 通过对象图解析 Profile，调用方无法在请求中指定另一分区。关闭 Profile 或父 Browser 时移除连接池，Runtime 关闭时先停止接收投递，撤销所有 job，再在状态锁外释放 Tokio 执行器。

`HttpOptions` 的 proxy 是显式代理 URI，空值表示直连。ca_pem 非空时使用指定的 PEM 信任库。max_body 限制解码后的正文大小，零表示 64 MiB。chrome_major 为零时不选预设，当前仅开放显式 149，其他非零值返回 NotSupported。reserved 必须为零。所有输入只借用至调用结束。

内置 HTTP 的成功结果沿用 OperationReply.data。Rust 运行时解析 `HPR1`：四字节标记后依次为 u16 状态码、长度前缀 URI、u32 头数量、每项带长度前缀的名称和值、剩余正文。整数及 u32 长度均为小端，长度按字节计。保留重复头，头值和正文不要求 UTF-8。响应头可能随解压调整。Rust 的 `HttpResponseView` 借用解析后的结果；C++ 只经响应视图访问数据，不再重复解析 HPR1。3xx、4xx、5xx 仍是成功传输。连接或 TLS 错误返回 ProviderFailure，正文超限返回 Overflow，均不交付部分数据。截止时间沿用原票据，零表示无操作期限。

请求快照保存 UTF-8 url/method/headers 和二进制 body；method 和头名称必须是非空 ASCII token，url/头值拒绝 CR/LF/NUL。保留输入方法和头顺序，不声称已实现 URL、HTTP 或 Web IDL 完整规范化。所有 view 只在调用期间有效；start 得到的快照 view 也须在返回前复制。

### 内置网络策略

ResourceRequestView 包含发起方 URL、三个 u32 枚举和可选 HTTP 回调。C++ 与 Rust 必须同步重建。全零策略保留 V8Runtime 的单跳传输语义，不是页面 Fetch 的默认配置。外部 provider 仅收到快照，不经过内置网络策略。

| 字段 | 取值与作用 |
| --- | --- |
| initiator | 发起方的绝对 HTTP(S) URL，按 origin 使用。仅 Transport 且非 SameOrigin 凭据可省略，此时初始目标为策略来源。页面调用方应显式传入。 |
| redirect | Manual 返回原始响应；Follow 最多跟随 20 次；Error 拒绝重定向。WS/WSS 总是拒绝升级重定向。 |
| credentials | Explicit 只用显式 Cookie；Include 按站点策略读写；SameOrigin 限同源；Omit 不读写。后三者禁止手填 Cookie。 |
| mode | Transport 返回原生响应；SameOrigin 每跳发送前校验；Cors 对跨源请求逐跳检查 ACAO，Include 还需 ACAC 为 true，且不允许通配来源。WS/WSS 不使用 Cors。 |

URL 消除点段与默认端口，HTTP 去片段，WS 拒绝片段。拒绝 URL 用户信息、非目标协议、受传输控制的头和 GET/HEAD 正文。普通方法规范为大写，扩展方法保留大小写。301/302 的 POST 以及 303 的非 GET/HEAD 改为 GET 并移除正文和相关头；307/308 保留方法和字节。跨源移除显式 Authorization、Cookie、Origin 和 Referer，按目标重新计算凭据。多跳共用原票据和截止时间。策略拒绝返回 ProviderFailure，尚不支持 CORS 模式下的重复输入头。HPR1 是宿主原始响应，尚未实现面向脚本的响应头过滤。

每个 Profile 持有内存 Cookie 表。通过策略检查的 HTTP 响应（包括中间跳）和成功升级均处理 Set-Cookie。WS/WSS 分别按 HTTP/HTTPS 匹配。按子资源语义处理域、路径、有效期、Secure、HttpOnly 网络发送、SameSite 和公共后缀；同路径按创建顺序，长路径优先。单条最多 4096 字节、每 Profile 最多 3000 条。暂不支持 Partitioned、磁盘持久化、顶层导航例外和 document.cookie。已处理的响应头不会因后续取消回滚。

provider_install 的四个回调均必填，每个 Runtime 只允许安装一次。安装成功后 context 的最终释放交给 close 回调；安装失败不调用 close，调用者仍拥有 context。回调在 owner、所有 Runtime/Inbox 锁外调用，必须非阻塞、不能跨 ABI 抛异常，也不能重入 Runtime API；重入被拒绝，不能借此驱动事件循环。port_clone/finish/cancel/destroy 是独立端口操作，允许在回调中使用。

resource_start 要求 OperationOptions.kind=Resource，复用原票据、文档和 deadline 校验。拒绝请求时输出不变、provider 不启动；接受后返回 ResourceLoadReply，端口和 waiter 的释放沿用 Scheduler API。start 返回错误、Rust provider panic 或成功却不返回 job 都使该操作失败，调用仍返回可收取失败的 waiter，不伪造空资源成功。错误 start 若同时返回部分 job，框架先 cancel 再 release；启动错误优先于尚未交付的 inline 消息。

provider 不另建完成状态机。OperationStore 是终态权威；协调层取走终态时同时移出 job，在锁外清理后才通知 waiter。普通完成/传输失败执行 release；取消、期限及文档/父级失效执行 cancel、release。两步均只尝试一次，前一步失败不跳过后一步。provider close 在全部任务 release 后执行一次。后台如仍有工作，须仅持有自己的普通数据和克隆端口，不能依赖已经 release 的 job/context。

清理错误不替换已有业务结果或取消原因，累计到 ResourceStats。RunOneTask 若本次产生清理错误，返回 ProviderFailure，TaskRun 输出不变；waiter 仍可收取原结果。生命周期变更成功表示票据/对象状态已变更，清理诊断需另读 ResourceState，最终 close 持续返回失败，不把已发生的副作用回滚。

Runtime close/destroy 在资源清理失败时返回 ProviderFailure；所有释放仍继续，waiter 仍被通知。**destroy 返回 ProviderFailure 时 Runtime 已销毁，不能重试或继续读取该指针。** WrongThread 等前置拒绝则不销毁。V8Runtime 的 Close 返回 false，并保留最终 ResourceState 快照；已经销毁的 Host 析构不重复清理或因已报告的 provider 错误终止进程。隐式析构的真实清理错误写入诊断输出。

ResourceStats.started 统计已建立票据的请求，active 统计仍登记的 job；completed/cancelled 分别统计正常/取消路径的 job 释放尝试。start_failures 也可能包含已有部分 job 的失败，与 cancelled 不是互斥分类。cleanup_failures 累计 cancel/release/close 的每次错误，last_error 保存最近观察到的启动/清理错误，reserved 必须为零。计数为框架观测，不证明失败的外部实现实际停止了所有线程或 I/O。

自定义 provider 沿用自己的普通字节与错误码。C++ fake provider 只编入测试目标，Rust fake 只在 cfg(test) 编译，正式构建不含 fake 实现。

### 预检和私有 HTTP 缓存

每跳先根据用户提供的方法和头计算预检条件，不把自动生成的 Origin 和 Cookie 算入待授权头。预检使用同一 Client、原票据与截止时间，不发送凭据或请求正文，不跟随跳转，不采纳 Set-Cookie。校验 2xx、允许来源、凭据、方法及头名。Authorization 必须显式授权，携带凭据时通配符不代替明确授权。每 Profile 最多 256 份精确许可，按来源、目标 URL、凭据、方法及排序后的头名区分。Max-Age 默认 5 秒、上限 7200 秒。每次实际响应仍校验 CORS。

HTTP 缓存只存完整 GET 200，最多 256 条、约 32 MiB 内容预算，按插入顺序淘汰。按 URL、来源、模式、凭据、Cookie 和 Vary 匹配；绕过 Authorization、Range、自带条件的请求，不存 Set-Cookie、Content-Range、Vary:* 或 no-store 响应。按 max-age、Expires、Date、Age 和驻留时间决定新鲜度。过期或 no-cache 时优先用 ETag，其次 Last-Modified；304 合并元数据，沿用已缓存正文。写方法的 2xx/3xx 使请求 URL 和同源 Location、Content-Location 失效，并阻止先前发出的 GET 回填旧值。同一 Profile 内按查询顺序分配序号。若已有匹配请求头的新条目，较早发出的 GET 可以向原调用方交付正文，但不能覆盖新条目。缓存锁不跨网络等待或 Python 回调。

当前不提供磁盘持久化、启发式新鲜度、分段响应拼接或并发冷请求合并。Profile 关闭时释放其网络状态。WS 升级不使用 HTTP 正文缓存。

### HTTP 回调与结果所有权

nr_request 与 nr_evaluate 共用 owner 命令队列、提交预算、HostOperation 和完成订阅。脚本返回 UTF-8；HTTP 返回按 size 读取的 HPR1 字节。若取消已在 owner 准备前登记，队列命令以 Closed 结束，跳过启动校验和 provider 调用。已创建资源票据的取消经 OperationPort 投递。提交时 Rust SDK 把脚本、导航 URL 或请求快照存入 Rust 命令。owner 直接消费请求快照并绑定原始票据。未消费的输入随队列项释放。

页面内部的 pyv8c_page_resource_start 由 Rust 解析文档代次、请求策略和期限。没有显式期限时使用文档默认预算。Rust 结算后按操作 ID 入队，每轮最多交付一项，队列非空时不阻塞。C++ 在调用处理器前移出句柄，忽略取消后迟到的编号。宿主请求仍使用原独立等待者。

内置 HTTP 每跳在生成请求头之后调用可选 HookSubmit。hook_id 是请求标识，不是 Python 指针；函数必须在 Host 生命周期内有效、非阻塞、不能跨 ABI 抛出异常。仅在提交期间借用输入。返回非零表示未接管，core 释放本跳票据。返回零后工作方必须恰好一次调用 HookFinish，传入 0 放行、200–599 提供响应或 -1 报错。HookActive 只能在消费前使用，不能与消费并发。取消会撤销接收端；工作方仍需释放自己的票据。回调响应继续使用原生响应、重定向和正文限制。WS/WSS 不接受该 HTTP 回调。

BrowserSession 按 Profile 持有强引用，池登记只持有弱引用。关闭 Browser 后禁止再登记，关闭 Profile 时移除对应条目。锁外释放 Python 引用，允许析构函数重入。

PyO3 只在注册时启用有界工作池。传输线程投递普通快照，工作线程 attach 后调用解释器，异常与原请求关联，最终由 result 或 wait 交付。退出时先关闭各 Host，再回收工作池，最后关闭平台。

### WebSocket 连接与事件

终态监听器发生可捕获的 Rust panic 时计入清理失败，继续处理剩余释放步骤。C ABI 回调必须自行处理异常，禁止跨 ABI 展开。

`pyv8c_websocket_start` 复用 ResourceLoadReply 和文档票据。内置 provider 接受无正文的 GET 和 ws/wss URL。默认 Explicit 且没有 initiator 时可显式提供 Origin、Cookie，Sec-WebSocket-Protocol 解析为不重复的 token 列表。升级控制头交给 wreq 生成。握手期间沿用操作绝对期限，owner 处理 Open 时解除该期限。

| SocketEvent | 回调借用的字节 |
| --- | --- |
| Open (1) | 协商子协议，未选择时为空 |
| Text (2)、Binary (3) | 完整 UTF-8 文本或二进制消息 |
| Close (4) | 小端 u16 关闭码与 UTF-8 原因，无关闭帧或无状态码时为空 |
| Error (5) | 小端 i32 传输错误码 |

Open 和每条消息各占一次 networking 投递。每条连接最多保留 16 个待交付入站事件，满时暂停读取。`pyv8c_websocket_send` 在 Open 前返回 Pending，关闭开始后返回 Closed。出站命令队列容量为 16，满时返回 Overflow，由调用方决定是否稍后重试。Profile 正文上限用于限制单条消息。

`pyv8c_websocket_close` 接受 1000 或 3000–4999，原因最多 123 个 UTF-8 字节。传入绝对截止时间，零表示从发起关闭起等待五秒。握手期间如需停止，使用取消入口。正常结束交付 Close，传输失败在同一次终态处理中依次交付 Error 和 Close。截止时间到达、主动取消、文档替换或所属对象销毁会撤销任务与未投递事件，waiter 返回对应取消原因。

回调在 owner 线程、状态锁外运行，禁止阻塞、重入或跨 ABI 抛异常。回调函数与上下文必须保持有效直到 waiter 结算，取消时不能依靠 Close 回调释放。需要继续发送或关闭时，在回调返回后的 owner 调用中执行。

## Execution ABI v8：类型化任务与 owner executor

`evaluation_prepare()` 限 owner，要求 Embedder 类别、非空当前文档票据与该文档已绑定的 Realm。它一次登记原 OperationStore 票据和独占消费 waiter，返回 EvaluationHandles；期限、目标和文档此时固定，worker 无法修改。前置失败保持输出不变。命令端口可晚于 Host 销毁，不持有 Runtime/V8 指针；释放不得与该端口上的调用并发。

`evaluation_post()` 接受一次完整 UTF-8 普通文本，先校验再复制。非法 UTF-8、嵌入 NUL、无效 buffer 不消耗单次提交权；重复提交、预先取消后提交返回 AlreadySettled。队列按 Embedder 来源接收，成功仅表示排队，出队时仍检查原票据和 deadline。取消标记与后续取消消息保证在出队执行前已取消的脚本不会进入 executor。`callback_prepare()`/`callback_post()` 投递没有源码的类型化 CallbackTask；它与脚本任务共享票据、Realm、deadline、取消及完成路径，callback 身份由 C++ 的 V8 注册表保活。当前命令的 ExecutionControl 可供 watchdog 观察取消并请求终止已开始的 JS；停止仍发生在 V8 安全检查点，不增加第二套操作终态。

[Runtime::drive](../src/rust/core/src/runtime/group.rs) 在检查定时器前读取唤醒代次。owner 命令、脚本和资源共用 Rust Inbox，锁内按来源轮转取一项，锁外准备并执行。队列为空且代次未变时，最多等到最近定时器或操作期限。每轮可继续处理导航、一个资源结果、一个就绪文档和一个到期定时器；文档按 Realm 轮转，存在就绪积压时不休眠。每个动作之间检查关闭信号。这是运行时调度轮次，不等于 HTML 的单个任务。

`pyv8c_runtime_run_one_with_executor()` 与普通数据任务泵共用选择器，禁止嵌套 pumping。executor/context 只在此同步调用期间借用，Rust 状态锁外调用；EvaluationView 的文本仅在回调期间有效。executor 必须完成同一票据；未完成、返回错误或 Rust 回调 panic 由任务泵结算为失败，避免 waiter 永久挂起。C++ callback 捕获 C++ 异常，跨 C ABI 不允许 unwind。普通数据版 runtime_run_one 若选中脚本而没有 executor，则将该操作报告为 NotSupported，不能假装成功。

V8Runtime 使用同一执行器处理同步与排队执行。同步入口自行消费结果，排队入口把结果消费交给原 waiter，避免重复操作、重复结果或双重消费。排队时间、Context 查找、编译、运行、文本转换、检查点都使用原绝对期限，执行前再次检查。普通 JS 异常的诊断文本放入 Failed 的 data；其 error 使用 InvalidArgument，未知终止用 Panic，超时通过原 Deadline 取消交付。EvaluationView 为 64 字节，末尾的 kind/reserved 区分 Script 与 Callback，读取方校验类型和保留字段。读取 OperationReply 时必须同时处理 state/error；任务泵返回成功仅表示本轮调度成功，不表示脚本业务成功。

取消、文档/父级失效、关闭沿用原 State 协调出口，清除排队命令并通知 waiter。TaskRun.Executed 也可能表示处理一条已取消或失败的命令，不能据此断言 JS 确实运行。Runtime 在 executor pumping 内拒绝 destroy，避免回调销毁正在借用的 owner 状态。原始 Runtime 指针仍须遵守不与销毁并发的总契约。

## Host Action v11：导航、文档加载与事件

`pyv8c_navigation` 在 owner 上同步接收 `NavigationInput`（104 字节），返回 `NavigationPlan`（176 字节）。输入的 URL、正文与响应头只借用至返回。返回的 URL、基址、来源和子节点数组由结果持有，非空 owner 必须交给 `pyv8c_navigation_free` 释放一次。C++ 使用 RAII，不持有指向活动树的指针。

`pyv8c_navigation` 仅公开 Lookup、Response、ChildRealms 和 BindTransport。顶层 Navigate、Reset 和 Advance 在 Rust 内调用，传输结果由 pyv8c_page_response 借用交付。Rust 根据 DOM 确定子帧位置和初始来源，校验导航序号、期限并决定是否替换文档。`pyv8c_web_install` 安装根窗口。`pyv8c_web_commit` 接收顶层 Realm 或子帧节点以及导航序号，成功时写出新 Realm；已失效的子帧提交返回成功且写零。失败时不写输出。

HostAction ABI v11 使用同步借用的 `WebHost`（72 字节，含上下文和 effect、frame、execute、fetch、queue、cancel、open、install 八个非空函数指针）。open 创建或替换 V8 Context，install 挂接 IDL 与文档；传给回调的计划仅在调用期间有效。Rust 使用已提交文档的正文、URL、基址与脚本许可，解锁后发出请求。fetch 返回 0 时必须写出非零请求 ID；Rust 登记该 ID，在 `pyv8c_document_response` 接收状态、最终 URL 与正文时解除登记。传输失败按状态 0 交付。

Rust 在插入子树、设置 src 或写入脚本文本后逐个核对候选脚本的活动文档、沙箱、连接状态及启动标记。内联脚本复用当前预算与 execute；外部脚本与解析器共用 fetch。URL 解析失败时 Rust 直接排入异步错误。`currentScript` 按所属文档从 Rust 执行栈读取。

`pyv8c_web_cleanup` 的 Realm 为零表示关闭会话，只清理当前适配器登记的 Realm，非零表示退役指定 Realm；仅 detach 时移除导航关系，替换文档时保留关系。Rust 决定清理顺序并保留首个错误，C++ 执行句柄操作。frame 回调收到的 NavigationPlan 只在调用期间有效，没有独立 owner，不可释放或保留。普通 `pyv8c_navigation` 返回的计划仍按 owner 释放。

`pyv8c_document_drive` 接收 Schedule 或 Resume，Retire 是 Rust 内部操作。Resume 每个 owner 任务最多领取一次，复用原票据、DocumentToken、取消信号和期限。Rust 决定等待、投递下一轮或结束；结束时先移出待取消请求，解锁后批量取消、释放退役事件句柄并由 Rust 结算导航票据，再按需通知父帧。后台脚本可在导航等待者释放后独立推进。仅已提交到该 Realm 的导航可完成，结算前先移出票据。`HostActionView`（56 字节）只在同步调用内有效，URL 和正文按显式长度读取。不得跨回调持锁、保留指针、重入任务泵、另开预算或跨 ABI 抛异常。

C++ 按指令编译执行经典脚本、连接 iframe 或派发指定事件。普通脚本异常不改变成功获取的外部脚本的 `load`，获取失败派发 `error`。每次回执后 Rust 重新校验文档和票据，失效、关闭或终止阻止后续通知。微任务检查点和票据结算仍由外层执行边界处理。Core 与 V8 Host 必须配套部署。

`pyv8c_event_listener` 接收 56 字节的 `ListenerInput`。函数身份由 V8 比较，Rust 为每个新登记分配 CallbackId，flags 低两位依次表示 capture 和 once。C++ 按 ID 持有函数句柄，独立 JS EventTarget 用私有引用和弱句柄管理。显式移除返回待释放 ID；once 在 Rust 领取时撤销，V8 取到局部引用后立即移除持久句柄。目标回收和 Realm 关闭用 `pyv8c_event_retired` 写入调用方提供的 u64 数组，返回的数量小于容量时队列已空。

`pyv8c_event_dispatch` 借用 ListenerInput 在 owner 上同步推进。操作 7 为内部事件，8 为脚本派发（flags 低位表示 bubbles）。`EventCall`（32 字节）给出回调 ID、目标、当前目标、阶段、bubbles、once 和 handler（属性处理器标记）；当前目标 0 指独立对象（object 非零）或 Window。每次调用前释放 Rust 状态锁，V8 仅在同次派发中复用事件对象。普通异常报告后继续，终止或宿主失败停止；文档失效后不再领取回调。动作号 7 保留为空缺，DOMContentLoaded 由单个动作驱动整条路径。

## Execution v4：独立控制、共享 watchdog 与两阶段关闭

EvaluationView 含借用的 `control` 指针，大小为 64 字节，末尾的 `kind/reserved` 区分 Script 与 Callback 并校验保留位。当前 Execution ABI 为 v8，命令携带统一时钟下的期限；在预登记命令和独立关闭控制基础上，还提供 watchdog 专用的中断 epoch 等待与唤醒入口。Runtime、DOM、Resource 与 Scheduler 版本以各自 ABI 头文件为准，不兼容读取旧 EvaluationView。

`execution_control_reason()` 只读取独立原子信号，返回 None=0、Cancelled=1、CloseRequested=2。任务借用控制持有该任务的取消身份，owner executor 返回后不能再用；Host 级控制由 execution_control_create 创建并拥有独立生命周期，必须用 execution_control_destroy 释放。控制不暴露 Runtime/V8 指针，读取和 request_close 可跨线程，destroy 不得与访问并发。

`evaluation_cancel()` 只影响该命令的信号。已交付终态后通常返回 AlreadySettled，Host 停止接受后返回 Closed；返回 0 仅表示请求被接受，不保证一定抢在自然完成前生效。它唤醒共享 watchdog；活动执行退出时撤销自身 ticket，过期命令信号不会转移给下一操作。取消与自然完成竞争可由终态先后决定结果，仍只交付一次。

`execution_request_close()` 在同一 Inbox 锁下拒绝后续投递、清空排队项并唤醒 owner。尚未最终 close 的重复请求返回成功；最终 Runtime close/destroy 后返回 Closed。所有新操作提交也拒绝，但已有 owner 清理入口仍可用。这个请求不执行 JS、provider 回调或 V8 资源释放。

owner 单任务泵在请求已存在或等待被唤醒时，调用原 OperationStore.cancel_all 并交付 waiter，返回 CloseRequested。活动执行观察到信号后请求 TerminateExecution，停止该操作的 watchdog、恢复终止状态，再沿用 cancel_all；Host 仍保持存活和 Session 租约，不通过提前清空 DOM 状态来强行关闭。Host 正式 Close 仍检查 owner、Run 深度和 Session 租约，然后完成 provider/DOM/Context/Isolate 的释放。

`execution_acknowledge_close()` 是 owner 执行边界的接线助手，只有已有关闭请求时才结算操作；无请求返回 InvalidArgument。它只取消并通知操作，不销毁 Runtime 或 DOM。取消/关闭不重写已交付结果，也不保证回滚已发生的 JS 副作用。未知 V8 终止仍报告失败；超时仍沿用 Deadline，不能一律归为主动关闭。

有限期限和控制信号共用进程内的 watchdog 服务。仍有 ScriptExecutor 存活时复用一个监控线程；它在 Rust 提供的中断 epoch/条件变量上等待，取消、关闭、票据登记和服务销毁会唤醒它，有期限时等待至最近截止时间。它只读取普通控制信号，并调用 V8 支持的跨线程 `TerminateExecution`，不进入 Context。没有期限的活动票据不会触发固定周期轮询。监控线程在活跃 ticket 归零且最后一个 executor 释放服务后退出。

每次 V8 执行注册独立 ticket，退出时在同一 watchdog 锁下撤销；终止与撤销因此串行化，已撤销票据不会再访问其 Isolate 或控制对象。超时、取消和关闭仍在执行边界识别原因并恢复 Isolate；Inspector 暂停由同一 ticket 中断并通过条件变量等待恢复，不执行普通页面任务，也不提供暂停预算豁免。阻塞宿主回调不能由 V8 watchdog 中断。截止唤醒精度受 OS 调度和 V8 安全检查点影响，不承诺实时延迟。

## Agent v3：有效来源、访问策略与微任务

AgentOrigin 为 Windows x64 的 56 字节普通输入 view；kind=0 新 opaque、1 规范化 tuple、2 显式继承 Realm。输入字节只在调用中借用；Rust 复制、校验并按 Profile/origin 身份分配 Agent ID。tuple 不接受大小写未规范化或无效字符，不替代完整 URL parser。跨 Profile 继承拒绝，源 Realm 必须已登记；不根据字符串猜 about:blank/srcdoc/blob 的来源。`agent_bind` 失败保持输出不变。

`pyv8c_agent_access` 通过 [WindowKey 和 WindowAccess](../src/abi/agent_abi.h) 区分来源检查、字符串、Symbol 和数值索引。来源检查不读取键，字符串仅在调用期间借用。Rust 对未知或已释放的 Realm 返回拒绝。V8 在目标 Context 的子窗口数组上执行索引读取，同源越界继续普通查找，跨源越界抛出 `SecurityError`。

`pyv8c_agent_release(runtime, realm, out)` 成功时写入 0 表示仍有 Realm 共用队列，写入非零 Agent ID 表示可回收该队列。重复释放返回 UnknownObject。Host 退役 Realm 时清除模板持久句柄，等 Context 的弱句柄被清空后才释放登记。Core 和 Host 必须配套部署。

C++ 将同 Agent Context 接到同一个 cppgc 根保护的 V8 队列。替换文档后，旧 Host 入口无效；retired Context 弱注册仍可识别同 Agent JS 引用，Session/JS 引用的实际生命周期独立。关联 Context 全部结束后释放 Rust Agent 登记和 C++ 队列。Host 最终关闭释放剩余队列，不能通过取消一个文档清空共享队列。

内部 callback 任务仍使用 EvaluationHandles，只把原操作 ID 放入 Rust 队列，V8 Function 保存在 C++ 表；任务结束/取消后消费原 waiter。Promise 拒绝通知走这条路径，普通属性读取不额外 checkpoint。每个 Promise 句柄附带初值为零的 u32 令牌。owner 独占令牌，调用 pyv8c_rejection_advance 由 Rust 决定排队、派发与释放。通知通过 Window 的 EventTarget 派发 PromiseRejectionEvent，只有 unhandledrejection 可取消。派发结束仍未处理的 Promise 改用弱引用，随后补挂 catch 才排队 rejectionhandled。

## Host v16：独立 Python 外层

原生 waiter 的结果仍只消费一次。host-client 的 `Operation` 在 Idle、Reading 和 Ready 间切换，只有取得 Reading 的线程调用 `nr_operation_wait`，等待期间不持有结果锁。其他线程通过条件变量等待，每次重试只使用自身绝对截止时间的剩余预算。Pending 只释放读取权并通知一个等待者；终态缓存后唤醒所有等待者。异步分发收到完成通知后，若同步线程正在读取，则等待其发布结果，否则以零等待取回已完成的回执。Python 的信号检查分片不重置总预算。

`nr_operation_trace_timeout` 只报告调用者实际等待超时，不改变票据状态。PyO3 检查信号时短暂返回的 Pending 不触发这一事件。`PYV8C_REQUEST_TRACE` 记录 HTTP 请求；`PYV8C_EVALUATION_TRACE` 记录脚本提交与执行边界。诊断事件含义见 [HTTP 请求诊断](../README.md#http-请求诊断)。

`nr_config_load` 在 SDK 内加载 IDL 和环境，`nr_browser_create` 接收不透明配置，内部借用 [IDL 视图 v8](../src/abi/idl_plan.h)。Rust 在创建 Browser 控制端前完成数据包校验及路由解析；C++ 复制视图头，借用七个只读切片。调用方保活计划至 `nr_browser_destroy` 完成，异步清理线程也持有同一租约。不能把 ZIP 数据直接当作结构体，不能使用旧版 Host 的调用签名。

`nr_page_create` 接收 Browser 控制端和 Profile ID，返回一个独立的 `PageHost*` 执行组端点及组内页面 ID。所有页面调用必须配对使用该端点和局部 ID。组只复制冻结的配置、回调地址和计划视图，诊断计数按 Profile 加锁聚合；禁止跨组传递 V8 句柄。调用方关闭 Profile 或 Browser 时，Rust 先通知范围内所有组，再逐个等待 owner 退出。所有端点的销毁都不得与调用重叠。

`nr_navigation_submit` 接收页面 ID、UTF-8 URL 和纳秒预算。调用方等待主资源和文档完成信号；owner 只处理请求提交、Realm 替换和文档任务，不嵌套驱动事件循环。返回 HostReply 中的最终 URL。主请求、子资源和脚本任务共用绝对截止时间。默认 30 秒，最长 24 小时。

`nr_profile_create` 建立 Profile。Rust 按已链接的计划解析成员和固定值类型，拒绝重复键和原生路由覆盖。首次建页前，显式注册可以覆盖环境默认值一次。批量配置在全部通过校验后加锁检查冲突，再一次提交。

`nr_page_create` 同步借用 Rust 封存的 `ExtensionEntry` 数组，Host 在返回前复制成员编号、顶层和子帧 JSON 或回调地址。回调数据由 Rust 保持至对应执行组全部关闭，PyO3 在锁外释放引用。`nr_profile_diagnostics` 仅查询或重置占位计数，由 HostReply 返回 JSON。Host 与 Python 扩展必须配套重建。

平台服务由 [platform_service.cpp](../src/cpp/embedder/platform_service.cpp) 管理。并发初始化共享一次启动，失败时保留首个错误码。每个 V8Runtime 在创建 Isolate 前取得不可复制的 `V8Platform::Lease`，构造异常时自动归还。正常关闭在 Isolate 销毁后归还。仍有使用者时，`nr_shutdown()` 返回 Pending（12），服务保持 Running。调用方应先关闭所有 Host，再重试。进入 Stopping 后拒绝新租约，同一轮关闭的调用者都等待平台线程退出。关闭成功后重复关闭返回 0，再次初始化返回 Closed（4）。

Host ABI v16 位于 `pyv8c_runtime.dll`，不链接 Python DLL。Browser 持有平台租约与 Profile 网络会话。Directory::create_group 在同一次目录加锁中预约建页并取得网络会话，在锁外调用 open；State::group_document 在 owner 创建文档并挂接租约。建页使用 RAII 管理预约，安装成功后按 Profile 发布执行组，所有退出路径都会归还预约。客户端与目录独立持有端点租约。关闭先封闭准入，在目录锁外通知全部执行组，再逐一等待退出。迟到发布被拒绝，未发布的执行组在归还预约前销毁。客户端通过 nr_page_close、nr_profile_close、nr_browser_close 请求关闭，nr_page_destroy 仅释放客户端租约。

[生命周期管理](../src/rust/core/src/browser.rs) 统一管理发布、注销和级联关闭。Browser 和 Profile 的重复关闭等待正在执行的关闭操作，owner 退出后才释放扩展回调。Page、Browser、Operation 与完成队列各自持有独立类型的非空端点。网络回调票据在提交被拒绝时将回复责任退还调用方，已接受的票据由工作线程消费一次。

Python Browser 被回收时只提交清理任务。[解释器退出](../src/rust/pyv8c/src/shutdown.rs) 先关闭仍登记的会话并排空后台回收队列，再停止异步分发、网络回调和平台。用户回调若仍持有 Browser 强引用，需显式关闭以确定释放时机。

HostReply 为 32 字节（status/storage/object/data/size），由 `nr_reply_free` 释放，不能用 Python/free 或 Rust reply_free。C 函数返回码表示调用层错误，HostReply.status 表示业务错误；两者都要检查。UTF-8 source 不含 NUL，结果是 JS String 转换文本。storage 由 Host 填写，调用方不得修改。结果只按 size 读取，没有末尾 NUL 保证。

Rust 创建组线程，在线程内分配 Runtime。C++ 在同线程创建 Isolate 并执行引擎指令。Rust 的 [drive](../src/rust/core/src/runtime/group.rs) 控制等待、任务选择及导航、文档、定时器推进顺序。外部 evaluate 在 Rust inbox 入队一次，选中时准备票据并在本轮执行。关闭时在队列锁外释放未执行命令，先销毁 V8 句柄再释放 Runtime。

[Rust SDK](../src/rust/core/src/abi/sdk/operation.rs) 在锁内切换 HostOperation 的准备状态，锁外创建票据、执行 JS 和等待 Rust waiter。owner 命令未执行即被丢弃时，生产者析构负责结束等待。

|准备阶段|取消行为|
|---|---|
|Queued|直接以 `Closed` 唤醒等待者，owner 随后跳过命令，不创建 Rust 票据|
|Preparing|记录取消，owner 发布准备结果前向刚取得的端口传递取消|
|Ready|准备已结束。成功时通过原端口取消，准备失败时保留已有错误|

提交预算包含排队耗时。每次 `wait` 的预算独立，等待准备和读取 Rust waiter 共用该次剩余时间。`Pending` 不消费结果。host-client 选出一个读取者，缓存终态供同步与异步等待者共享。跨线程可等待或取消，销毁不得与同一对象的调用并发。

`nr_operation_wait` 将 Rust 结果字节移交给 HostReply，标签在 Rust 侧释放。host-client 用 Arc 共享只读 ReplyBytes，最后一次 Drop 调用 nr_reply_free。SDK 结果及诊断 JSON 统一由 Rust 分配并经 nr_reply_free 释放。建页和文档替换只写状态与对象编号，空正文使用空指针和零长度。结果可晚于页面关闭释放，持有期间必须保持 DLL 加载。host-client 解码 HPR1 并校验所有长度和 UTF-8 字段。PyO3 将类型化响应构造成 Python Response，响应正文和每个头值各复制为 Python bytes。

HostExtension 通过 ExtensionResult 返回实际长度的字节和释放函数。成功与错误载荷均由 C++ 在消费后通过 RAII 调用原分配方的释放函数一次。已实现 DOM 不用 Python extension 中转。扩展在 owner 的预算调用栈内执行一次，JSON 输入快照、输出上限 1 MiB，不能 unwind 跨 C ABI，也不能同步重入外层 API。Python 异常转为失败载荷，非 JSON/超容量结果不能伪造成功。V8 预算无法强制中断正在阻塞的 Python 回调。


## 完成订阅与 PyO3

`pyv8c_waiter_subscribe` 同时处理先完成和先订阅两种顺序。重复订阅返回 `AlreadySettled`。内部 V8 回调注册时 Rust 接管令牌，即使登记失败也释放一次。公开 SDK 直接调用 Rust OperationWaiter::subscribe。通知在 Runtime 和邮箱锁外执行，只向 CompletionQueue 投递一个键，不进入 V8 或 Python，也不消费操作结果。

顶层导航、iframe、文档资源和 Window.fetch 由 ResourceDispatcher 持有 port、waiter 与 V8 回调。Rust 在登记时指定 owner 完成路由，不经过宿主 CompletionQueue。每轮只派发一个操作编号，C++ 在调用前摘除句柄并收取一次结果，响应视图只在交付期间有效。取消先注销编号再取消 Rust 操作；迟到编号找不到句柄即丢弃。回调中新结算的请求留待后续轮次。关闭停止交付并释放全部剩余句柄。

内部一次性回调先在 owner 登记 V8 函数，再订阅 waiter 并投递任务。通知令牌只持有共享队列状态和预分配的操作编号节点。最外层 Run 返回前，CallbackRegistry 在锁内批量取出完成编号，在锁外读取结果并释放函数。关闭时先停止接收通知，再销毁句柄和 waiter。迟到通知只释放令牌，不访问 Registry 或 Isolate。Promise 拒绝记录另按 Rust 状态和 V8 弱引用清理。


已关闭的队列拒绝新订阅。准备完成后立即登记失败时，错误直接返回调用者。准备前已接受的订阅若后续绑定失败，Host 保存错误并通知一次。队列关闭唤醒等待者，迟到的通知仅释放令牌。共享状态可晚于队列句柄释放，句柄销毁不得与访问并发。Python loader 和 interceptor 在回调返回后复核票据。已失效时跳过响应转换，避免继续触发属性访问，也不缓存迟到异常。正在执行的 Python 代码不能被强行中断。

PyO3 模块通过独立 host-client 调用 Host ABI，不直接链接 core，不读 Runtime 内部结构。HostReply 布局由 C++/Rust 编译检查，Host 版本与领域版本在初始化核对。PyO3 以 abi3t-py315 构建一份扩展，wheel 中部署匹配的运行时 DLL 和 ICU 数据。

每个支持的解释器一条完成分发线程，异步订阅表保存 Python loop/future 和 Arc 操作。原生通知只入队，分发线程取结果后 attach，并调用所属 loop.call_soon_threadsafe；用户 Future 回调在 loop 上执行。Future 取消只发原生取消；Host 关闭结算票据，最终关闭分发器会排空/释放剩余订阅。loop 已关闭时释放登记与结果，不在已关闭 loop 上伪报成功。禁止子解释器使用，不能在 finalize 后重新 attach。

显式扩展由 PyO3 层稳定地址对象保活，原生只借用 callback/data 到 owner 清理结束；core 无 PyObject。关闭返回后释放扩展引用，Python finalizer 可能执行用户代码，因此释放发生在内部锁外。模块声明不需要 GIL，但所有共享状态仍用短锁保护；普通 Python 的原生等待释放 GIL，回调进入 Python 才 attach。Python 级同步重入由原生线程 TLS 拒绝，不依赖 ctypes 回调线程状态。

`pyv8c_timer` 仅在 owner 线程调用。Wait 返回到最近截止时间的纳秒数；Pop 取出到期任务，Claim 在进入 JS 前重新核对登记，Finish 仅重排仍有效的 interval。Detach 撤销整个 Realm 的登记和时间基准。
