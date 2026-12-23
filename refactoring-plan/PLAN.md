# pyv8c Web API 建设计划

以当前 `src/` 和本机 145、154 两套 IDL 为基线。每批交付一段可用的页面行为。动态 IDL 负责暴露与反射，Rust 负责签名链接、对象状态、算法和生命周期，C++ 负责 V8 值转换、包装器和执行，Python 保留公开 API、工具和显式扩展。禁止为普通成员逐项增加 C++ 分支或 Python 中转。

## 路线

| 阶段 | 交付与验收重点 | 进度 |
|---|---|---|
| W0 | 普通 DOM 调用的类型化参数与异常协议。用真实成员验证对象、可空、布尔、可选参数、异常和重入 | 已完成 |
| W1 | 动态 DOM。创建、插入、移动、移除、替换和克隆节点，验证文档归属、身份和释放 | 已完成 |
| W2 | 选择器与集合。查询、匹配、最近祖先、静态和实时集合共用 W1 的树 | 已完成 |
| W3 | 事件循环和时间。复用 owner 唤醒和 V8 微任务队列，补齐定时器、单调时钟、嵌套与文档取消 | 已完成 |
| W4 | 事件与观察。复用 EventTarget，沿动态树捕获与冒泡，实现 Event、CustomEvent、MutationObserver 和微任务顺序 | 已完成 |
| W5 | 数据对象。补齐 URL、URLSearchParams、Blob、File、编解码、structuredClone 和传输校验 | 已完成 |
| A1–A8 | W6 前核查 [架构红线](../AGENTS.md)，收敛参数计划、任务、克隆、观察者与跨线程回调 | 已完成 |
| W6 | 页面网络。基于已有 Rust 网络实现 Headers、Request、Response、Fetch、XHR、AbortController，接入 Blob URL 读取，验收 Promise、取消与迟到响应 | 已完成（常用异步范围） |
| W7 | 文档加载和 iframe。统一解析与动态脚本、阻塞和 defer 顺序、父子导航、同源限制、文档替换 | 已完成（经典脚本与常用 iframe） |
| W8 | 样式和布局。声明解析、规则匹配、级联、计算值、失效、几何及布局共用一份树和样式状态 | 已完成（常用 CSSOM 与布局） |
| W9 | Worker 和跨 Realm 通信。独立 owner、MessageChannel、MessagePort、克隆传输与终止 | 已完成（DedicatedWorker 常用范围） |
| W10 | Web Storage、Canvas 2D、SVG 几何和媒体查询。验证跨页隔离、像素、矩阵和视口变化 | 已完成（常用范围） |
| [N0–N10](#n0n10-独立传输与-clienthello-配置) | 独立于 IDL 和 Environment 的传输策略，含 ClientHello 受支持字段的显式配置 | N0–N10 已完成 |
| [U0–U7](#u0u7-仅使用-wreq) | 固定最新 wreq 的 Git 修订，Rust 管理传输配置、预设与会话，验证协议互操作和升级成本 | U0–U7 已完成 |
| [T1–T9](#t1t9-tls-协议能力与互操作) | 分离 TLS 能力、策略与预设，验证真实握手、证书及连接行为 | T1–T4 已完成，T5–T9 暂停 |
| [L1–L8 可靠运行日志](LOGGING.md) | tracing、Browser 级共享内存发布与独立 Rust writer；默认 Loguru 风格文本、可选 JSONL、Python API、背压与异常恢复 | L1–L8 已完成；双 ABI、强退恢复、Chrome 对照与性能验收记录见 LOGGING.md |

**阶段复核：** [W0–W10 架构审查与性能复测](W0-W10-REVIEW.md) 记录整改前的复现与测量。下表记录修复和验收，不把旧报告中的失败当作当前结论。

W1 先打通建树到读回，W2 在同一状态上查询。W3 可以独立于选择器推进，W4 依赖树和调度。W6 复用 W3、W5，W7 再接动态资源。W8 复用 W2 的匹配器，W9 复用 W3、W5、W6。每批可根据 Trace 反映的实际阻塞调整优先级。

## W10 后集中整改 R1–R9

以 `c2f4203` 的[复测数据](W0-W10-REVIEW.md)为对照，先恢复身份和时序，再优化成本。Rust 负责状态、调度及失效。C++ 仅补 V8 缺少的跨 Context 身份传递、值/槽位转换、回调检查点、引用边和外部内存记账；句柄由所属 Context 持有，结束、退役或弱回调释放。跨 DLL 仅传稳定票据、借用数据或有明确归还路径的租约。

| 批次 | 工作及验收 | 进度 |
|---|---|---|
| R1 | [消息传输](../src/rust/bindings/src/messaging.rs)在转移和释放时撤销通知，按目标、endpoint 和 Realm 复核；区分关闭与转移，端口按需创建。派发结束只归还租约，事件元数据随包装器释放 | 已完成 |
| R2 | [观察者](../src/rust/web/src/observers.rs)按共享微任务队列安排通知，保留每个回调的 Realm。中断清理失效批次，移除子窗口只清理其登记 | 已完成 |
| R3 | [XHR](../src/rust/bindings/src/data/xhr.rs)按构造 Realm 查找唯一客户端。Fetch 取消携带 Realm 和票据；[文档替换](../src/rust/bindings/src/service/loading/steps.rs)在旧 Context 退役前拒绝在途 Fetch，再复核重入后的导航 | 已完成 |
| R4 | [事件返回协议](../src/abi/effects.h)分离用户值、内部槽位和保活引用。宿主消息按监听器执行检查点，同步 dispatchEvent 保留当前调用栈 | 已完成 |
| R5 | document.cookie 读取 [Profile Cookie 表](../src/rust/core/src/cookies.rs)；[环境配置](../src/rust/pyv8c/src/lib.rs)整批验证后生效，环境覆盖仅标记 Trace 来源，不重复生成 V8 值 | 已完成 |
| R6 | [链接器](../src/rust/bindings/src/plan.rs)按启动依赖预安装，首次包装在目标 Realm 补齐品牌。保留原型、顺序、内建函数引用与跨 Realm 隔离 | 已完成 |
| R7 | [静态列表](../src/rust/bindings/src/service/graph.rs)增量维护根引用；观察者按目标和祖先检索。未连接节点不冲掉文档快照，[布局](../src/rust/web/src/tree/style.rs)按读取需求求解 | 已完成 |
| R8 | 请求正文使用不可变 Blob 租约，等待者借用已发布结果。Storage 键改用 UTF-16 表；只读环境值提前命中缓存；小参数内联。IDL 目录合并为一次读取，Delivery 从 96 缩至 72 字节 | 已完成 |
| R9 | [位图](../src/rust/web/src/tree/canvas.rs)在 Rust 统计容量，V8 记账与 GC 解耦；Worker 完成时仅等本端点的消息及在途租约 | 已完成 |

### R1–R9 验收

- 复用 `build/runtime-ninja`。Rust 工作区 23 项、原生 3 项、SDK 2 项通过。Clippy、Ruff、[源码布局](../tools/check_layout.py)和 [PyO3 审计](../tools/audit_pyo3.py)通过。3.15 与 3.15t 使用同一 wheel，各通过 [wheel 自检](../src/tests/wheel.py) 和全部 23 项 pytest，GIL 状态分别为开和关。公开 SDK ABI 仍为 16，内部 Engine 和绑定视图同步升级，见[所有权契约](../docs/ABI.md)。
- 本机 Chrome 145.0.7632.162（896 接口）、154.0.8030.0（917 接口）各取对应版本归档，两种 Python × 关闭 Trace、bindings、deep，共 12 组[同页对照](../tools/compare_chrome.py)全部匹配。核验反射及已有行为集，不代表所有暴露成员均已实现。未增加对外 Web API 成员。
- 双版本专项：连续转移、失败重试、关闭后转移和 iframe 移除后端口身份一致。窗口消息顺序为 A、微任务、B，同步派发为 A、B、同步返回、微任务。跨文档收养后静态列表成员和样式正确；Storage 空键、控制字符与孤立代理项保持原样。另验证借用 XHR getter、跨窗口 Abort、HttpOnly 过滤以及环境固定值的只读身份。
- 每个 IDL × Python 组合各 5 轮：同步脚本、微任务、观察者回调超时后只交付下一轮有效记录；子窗口替换和移除时旧 Fetch 以旧 Realm 的 `TypeError: Failed to fetch` 拒绝，旧响应不会调用成功监听器或影响新文档。替换时父页面已排队微任务先执行，移除时顺序相反，与 Chrome 一致。

### R6–R9 性能与释放

W10 使用整改前留存并按 staging 摘要核对的 wheel，R9 使用本轮 wheel。两者均用 IDL 154、关闭 Trace、同一 [本地 HTTP 基准](../tools/bench_navigation.py)。单进程多协程，1 Browser、4 Profile、64 Page。每页预热 2 次，再跑 5 轮，每轮每页 4 次导航。每组 4 个独立进程，正反序交替；16 个进程逐一验证页面结果和每进程 4,224 个请求，共 67,584 个。表中各项均为进程中位数；P95 在每进程 1,280 次 goto + evaluate 中取，运行内存为各轮末私有内存中位数，非峰值。关闭列是 Browser 关闭即刻的进程值。

| Python | 产物 | 建页 ms/页 | 吞吐 页/s | CPU ms/页 | P95 ms | 运行 MiB | 关闭 MiB |
|---|---|---:|---:|---:|---:|---:|---:|
| 3.15 | W10 | 11.28 | 599.30 | 22.44 | 190.15 | 1,220.84 | 53.06 |
| 3.15 | R9 | 8.91 | 742.90 | 18.09 | 159.60 | 1,248.07 | 53.63 |
| 3.15t | W10 | 10.82 | 592.97 | 22.85 | 186.92 | 1,358.98 | 165.96 |
| 3.15t | R9 | 8.88 | 705.77 | 18.59 | 174.74 | 1,373.21 | 170.75 |

3.15 / 3.15t 的吞吐提高 23.96% / 19.02%，每页 CPU 降低 19.39% / 18.64%，P95 降低 16.07% / 6.51%。运行中私有内存增加 2.23% / 1.05%。这是组合改动在这份页面上的结果；两种 Python 的差额不能直接归因于 GIL。

- **安装时机。** 145 / 154 空白文档挂载后，已物化构造器由 [W10 的 109 / 110](W0-W10-REVIEW.md) 降至 49 / 50。每版 5 个独立 Isolate 各测 100 次替换，建 Realm 中位数为 5.70 / 5.88 ms，挂载为 1.05 / 1.09 ms。另每组 50 个新 Realm 中，组合读取 body、DOMRect、MessageChannel 和 Event 的第一次 evaluate 中位数为 254 / 323 µs，P95 为 375 / 492 µs；第二次中位数为 15 / 16 µs。含编译和对象创建，不能当作单次 ABI 成本。
- **强制 GC。** 两版各连续创建 3 批、每批 4,096 个通道（两端都读、只读一端、都不读）；回收后每批存活通道与端口都为 0。仅通道存活时，端口的自定义属性和身份不丢失。6 张 2,048² 位图的实际外部容量为 96 MiB，重设尺寸、reset 和 clearRect 后为 64 MiB，GC 后为 0；退役与会话销毁也归零。对照 Rust 容量和 V8 ExternalMemoryAccounter；本版 V8 的 HeapStatistics.external_memory 只统计 backing store。
- **关闭循环。** 每种 Python 各在同一进程重复 8 轮，每轮 4 页、每页 3 次导航，包含 iframe、Worker、通道、长定时器、观察者、Storage 和 Canvas。每轮线程和句柄从 20 / 131 到 31 / 157，关闭后均回到 20 / 131。3.15 / 3.15t 首轮关闭后为 42.49 / 91.99 MiB，第八轮为 43.25 / 83.93 MiB。有限轮次不能排除长期增长。

下表按 3.15 / 3.15t 列值；规模实验各预热一次，取 5 轮中位数。JS 循环取正反序两进程各 5 轮中位数的均值。等待者只测已完成结果的读取，4 线程列为摊销耗时。

| 本地负载 | W10 | R9 |
|---|---:|---:|
| 静态列表保留 2,000 个节点，逆序移除全部，ms | 707.86 / 689.02 | 6.61 / 6.83 |
| 1,000 个无关观察者，写一次属性，µs | 6.84 / 6.53 | 1.10 / 1.13 |
| 改未连接节点 class 后读几何与样式，µs | 7,520 / 7,919 | 7.01 / 7.25 |
| 改已连接父级 class 后同样读取，ms | 7.44 / 7.74 | 8.11 / 7.56 |
| 4 MiB XHR arraybuffer 命中，µs | 683.33 / 577.22 | 1.60 / 1.30 |
| 16,384 个控制字符组成的 Storage 键枚举，µs | 2,307 / 2,286 | 11.04 / 10.99 |
| navigator.languages.length，ns | 1,185 / 1,199 | 261 / 263 |
| document.body，ns | 836 / 827 | 1,011 / 857 |
| 4 MiB 响应，单等待者重复读取，µs | 1,383 / 1,111 | 619 / 130 |
| 同一响应，4 个等待者，µs/结果 | 1,292 / 671 | 684 / 131 |

剩余成本：已连接父级变化仍会触发文档级联和布局，`document.body` 高频读取未改善。可写 JS 缓冲区与 Python 返回值仍需独立所有权。保留跨异步边界的必要复制；本次没有更换文档快照格式。

本机证据：`build/r1-r9/` 下的 `full3.log`、`pytest3.log`、`audit3.log`、`comparison/`、`coverage-*.json` 及 `review/` 的 `summary.json`、`images.json`、`realm-*.csv`、`gc-*.csv`、`r3-*.json`、`parity-*.json`。R9 wheel SHA-256：`8e89b3b9cebda2e620b2d502979b64e8ce985dc451adb3abaa82e3bdbb4eb9d0`。构建目录不随 Git 发布。

## N0–N10 独立传输与 ClientHello 配置

目标是用外部数据选择后端支持的标准传输策略。配置在 Browser / Profile 创建时解析，不在请求时读文件或回调 Python。已有连接不重新协商，变更新建 Profile。默认沿用现有网络行为，不更换后端、不引入预设库，不改变 C++、V8 或 SDK ABI。公开配置只有当前结构，不保留 schema 历史版本字段或兼容校验。

| 批次 | 交付与验收 | 状态 |
|---|---|---|
| N0 | 对照两个 wreq 版本的编译特性、运行时协议能力与升级成本 | 已完成 |
| N1 | Rust 定义 Transport、严格输入校验和不可变有效快照；拒绝未知字段、重复键、类型及范围错误 | 已完成 |
| N2 | 同步和异步 Browser / Profile 支持字典、JSON 路径和只读快照；按字段继承、独立冻结 | 已完成 |
| N3 | 在 Profile 的惰性 Client 创建点应用配置；复用请求、逐跳策略与取消链路，环境覆盖后保留配置 | 已完成 |
| N4 | TLS 1.2 / 1.3 版本区间及独立信任根；验证协商、证书与主机名失败 | 已完成 |
| N5 | HTTP 自动协商、HTTP/1.1、HTTP/2 与 gzip，核对服务端协议和客户端正文 | 已完成；HTTP 与 gzip 沿用 wreq 默认值 |
| N6 | 显式代理、连接池、建连和读取超时；操作绝对截止时间与关闭优先 | 已完成；连接池沿用 wreq 默认值 |
| N7 | 公布运行时能力与配置格式，确保不支持的选项明确失败，外部配置可以独立更新 | 已完成 |
| N8 | 本机回环验收正式 wheel，覆盖多 Profile 隔离、导航、Fetch、XHR、Worker、hook、超时、取消与关闭 | 已完成，3.15 / 3.15t |
| N9 | 收尾审查、增量构建、双 Python 全量、双版本 Chrome 行为对照、性能和资源复测、更新文档 | 已完成 |
| N10 | 精简 Transport 公共配置，公开 wreq/BoringSSL 支持的 cipher、curve、sigalg、key share 和扩展顺序设置；读取 ClientHello 验证实发内容 | 已完成 |

### N0 网络传输能力审查

**N0–N10 历史基线：wreq 6.0.0-rc.31。** 下表是当时两个发布版本的对照。当前生产版本和验收结果见 [U0–U7](#u0u7-仅使用-wreq)，不能用发布版的版本号或测试结果推断该修订的能力。

### 后端差异

| 对照项 | [N0 基线 6.0.0-rc.31](https://docs.rs/wreq/6.0.0-rc.31/wreq/struct.ClientBuilder.html) | [候选发布版 0.16.5](https://docs.rs/wreq/0.16.5/wreq/struct.ClientBuilder.html) |
|---|---|---|
| wreq 声明的最低 Rust / 本机实测 | 1.85 / 1.97.1 | 1.98 / 1.98.0 |
| 两份隔离锁文件的依赖差异 | lru 0.18.5 | lru 0.19.2；除 wreq、lru 外，依赖包名和版本相同 |
| 公开构建接口（源码比对） | 提供自定义 timer、executor | 去掉上述两个入口；新增 cookies-psl 特性，当前项目自行管理 Cookie |
| 相同 core 源码、相同特性 | 5/5 通过 | 5/5 通过，无须修改请求代码 |

两版均解析到 btls / btls-sys 0.5.6、wreq-proto 0.2.6。对比源码，两版共有 62 个 ClientBuilder 公开方法名，TlsOptionsBuilder 的 27 个公开方法名相同。统计包含受条件编译控制的声明，不代表在 Windows 上全部启用或行为完全相同。候选版没有为本次验证的策略增加必要能力，却要求提高本机工具链版本。

### 配置的生效边界

| 层级 | 结论 |
|---|---|
| 构建时 | N0 工作区和两个实验都启用 default、tokio-rt、webpki-roots、gzip。HTTP/2 已可用。ws、brotli、deflate、zstd、socks、system-proxy 未启用，配置文件不能开启缺失的 Cargo 特性。 |
| Profile 客户端 | [Session::transport](../src/rust/core/src/network.rs) 按 Profile 延迟创建 Client 与连接池。N10 将代理、建连/读取超时作为扁平通用项；HTTP 自动协商、压缩和池设置用 wreq 默认值。已存在连接不会因配置变更重新协商。 |
| 单次请求 | [Request::send](../src/rust/core/src/request.rs) 先询问显式 interceptor / loader，直接返回响应时不经过网络握手。请求头、Cookie、CORS、逐跳重定向仍由 Rust 请求策略负责；读取超时不替代 Session 的绝对截止时间和取消协议。 |
| 预设与配置 | [独立原型](../tools/network-probe/README.md) 的依赖和特性不同。wreq-util 的预设及枚举序列化只能选择已有选项，不能靠增加一个版本名称安装新协议行为。JA3 / JA4 是观测摘要，不能当作完整传输配置。 |

### 本机验证

两版分别编译同一份 Rust 探针，各自在一个进程内读同一份外部 JSON，按配置新建 Client。Node 回环 HTTPS 服务记录实际 TLS、ALPN、HTTP 版本、连接 ID 和 gzip 协商；客户端校验响应体与 302。两版结果一致：

| 配置 | 服务端实测 | 同一 Client 的两个顺序请求 |
|---|---|---|
| 自动，TLS 1.2–1.3，gzip 开 | TLS 1.3，h2 | 复用 |
| HTTP/1.1，TLS 1.2，gzip 开 | TLS 1.2，http/1.1 | 复用 |
| HTTP/1.1，TLS 1.3，gzip 关，空闲上限 0 | TLS 1.3，http/1.1 | 新连接 |
| HTTP/2，TLS 1.3，gzip 开 | TLS 1.3，h2 | 复用 |
| HTTP/2，TLS 1.2，gzip 关 | TLS 1.2，h2 | 复用 |

每组独立 Client 均使用不同连接。只支持 TLS 1.2 的服务在允许区间内协商成功，限定 TLS 1.3 时失败；未受信证书、主机名不匹配均被拒绝。响应头和正文分别停滞，设置 200 ms 读取超时，两轮实测在 212–216 ms 返回超时，随后同一 Client 请求成功。探针自行拒绝 7 类非法输入；这还不是生产校验器。两版探针均通过 Clippy。没有执行新 wheel 全量或 Chrome 对照，本轮结论限于 Rust 后端和本地协议互操作。

**接入边界。** Environment 继续管理设备、语言及相关请求头；[重建 Network](../src/pyv8c/sync_api.py) 时沿用该 Profile 的传输策略。不要把后端的 Builder 或预设枚举当作公开数据格式。

本机证据：`build/n0/` 下的 `capabilities.json`、`current-test.log`、`candidate-test.log`、`profiles.json`、`verified.json`。在仓库根目录运行 `build/visit315/Scripts/python.exe -X utf8 build/n0/verify.py` 可用保留的两个探针重测，结果另存为 `repeat.json`。构建目录不随 Git 发布。

### N1–N9 实施与验收

- Rust Transport 只保存经严格 serde 校验的不可变设置，Arc 快照在 Browser 与 Profile 间共享；重复对象键由 visitor 拒绝。Profile 可空字段用 `null` 恢复该字段的 wreq 默认值。CA PEM 必须由完整证书块组成，显式代理被约束为无认证的 HTTP(S) origin，坏路由不会退回直连。
- 同步、异步入口统一为 `Browser(transport=...)` 和 `browser.new_profile(transport=...)`。字典在 Rust 立即序列化，JSON 文件立即读取；配置会按字段继承并冻结。`browser.transport` 与 Profile 的返回字典是独立副本，修改它不改变有效状态。`transport_capabilities` 来自 Rust 后端能力表，TLS 字段和算法列表有唯一来源；HTTP 协商、gzip 和连接池沿用 wreq 默认值。
- 每个 Profile 的 `Session` 持有同一个快照，第一次建立 Client 时应用 TLS、信任根、代理和超时。导航、文档子资源、Worker、Fetch、XHR、CORS 预检及宿主请求无独立直连。环境请求头发生变化重建 Network 时沿用 Transport；已有连接不变更策略。
- 正式 wheel 的 Node HTTPS 回环测试在两个 clean Python 环境各通过。5 组外部配置核验 TLS 1.2/1.3、HTTP/1.1/2、gzip、复用与 Profile 隔离；HTTP 和 HTTPS 代理、TLS/主机名/证书失败、连接及读取超时、Fetch/XHR/Worker 与真实取消和 close 均通过。对应结果在 `build/n1-n9/transport-315.json` 和 `transport-315t.json`。
- 双解释器各有 24 个 Python 测试通过；Rust workspace、原生 3 组、SDK 2 组和 Clippy、Wheel 审计及布局检查通过。匹配 IDL 的 Chrome 145 / 154 对照在两种解释器、关闭 Trace / bindings / deep 三种模式下通过，共 16 份结果文件。
- R9 → N9 本地整页测试按相反次序 4 轮交替，1 Browser / 4 Profile / 64 Page，每进程核对 4,224 请求（总计 67,584）。中位数如下；单轮差值处于运行波动范围，不宣称吞吐提升或性能无回退。

| 解释器 | build | 建页 ms | 页 / s | CPU ms/页 | P95 ms | 私有内存 MiB | 关闭后 MiB |
|---|---|---:|---:|---:|---:|---:|---:|
| 3.15 | R9 | 8.69 | 759.20 | 18.26 | 156.60 | 1,115.07 | 51.62 |
| 3.15 | R9 | 8.64 | 748.56 | 18.13 | 158.99 | 1,188.17 | 53.27 |
| 3.15 | N9 | 8.64 | 767.54 | 17.95 | 158.19 | 1,189.21 | 53.09 |
| 3.15t | R9 | 8.69 | 747.06 | 18.43 | 161.49 | 1,411.54 | 169.08 |
| 3.15t | N9 | 8.65 | 740.33 | 18.33 | 164.16 | 1,364.54 | 172.54 |

N8 完整本机 fixture 可由 `build/visit315/Scripts/python.exe -X utf8 tools/network-probe/verify_transport.py --python build/runtime-ninja/verify-315/Scripts/python.exe --output build/n1-n9/transport-315.json` 重跑；解释器改为 `verify-315t` 生成第二份。Chrome 及整页性能数据来自 `build/n1-n9/compare.log` 和 `review/nav-summary.json`。N0 双版本编译与协议证据在 `build/n0/`。

最终 wheel SHA-256：`53d84f283f53027e656e7d68c9e2ef1822eba00a5a551da4372483f21f8c43f8`。最终 Python 验证是 `build/runtime-ninja/python-verification.json`；3.15 / 3.15t 各通过 24 项。表中是 R9/N9 各四个进程结果的中位数，运行内存与关闭后内存的波动来自同机页面生命周期，不据单轮值断言内存优化。

### N10 Transport 与 ClientHello（升级前记录）

N10 精简了公开 Transport：通用配置只有 proxy 和可选 connect/read timeout，TLS 高级字段按需设置。HTTP 版本偏好、gzip 和 idle pool 不再重复暴露为应用策略。Browser/Profile 继承与快照仍由 Rust 完成；已有 Client 和连接不会热更新。

- 当时的 Rust Client 将命名选项传入 rc.31 及配套 BoringSSL。cipher_suites 分 TLS 1.2、TLS 1.3 两份有序列表；当时自定义时 tls12 必须非空，tls13 可空以保持 BoringSSL 默认值。当时指定 TLS 1.3 suites 依赖 TLS 1.2 基础列表。该限制已在 U3 移除。
- curves 控制支持组顺序；sigalgs 控制签名算法顺序；key_shares 控制 TLS 1.3 初始 key share 组。key share 必须是 curves 的有序子序列；对 TLS 1.2-only 不开放 key share，TLS 1.3-only 配置也不能仅用 RSA PKCS#1 签名方案。
- extension_order 只接受此 BoringSSL 构建提供的扩展名，表达已知扩展的优先顺序。它不会注入或删除扩展；没列出的扩展仍依协议和 BoringSSL 设置发送，尾部顺序可能随机。GREASE 只提供开关，不能指定任意值。
- 命名值、重复条目和组合约束在 Rust 快照创建时校验。证书链和 hostname 校验保持开启。

日常与高级设置示例见 docs/NETWORK.md。tools/network-probe/client_hello.py 只监听回环地址，服务端解析 ClientHello 并仅回传算法编号，不保存随机数和密钥交换字节。两种解释器都实测 TLS 1.3 suites [0x1301, 0x1303]、groups [0x0017, 0x001d]、sigalgs [0x0804, 0x0403]、key share [0x0017]、扩展顺序前三项 [10, 13, 16]；TLS 1.2-only 配置实发 [0xc02f]。本机分别协商到 TLS_CHACHA20_POLY1305_SHA256 和 ECDHE-RSA-AES128-GCM-SHA256。未列出的扩展尾部在握手间可能变化，符合底层排序规则。

复用同一 wheel，对 Python 3.15 和 3.15t clean interpreter 各跑完整 24 项 Python suite，ClientHello TLS 1.2/1.3、HTTP/2、gzip、代理 CONNECT、证书和 hostname 拒绝、超时、页面资源、Fetch、XHR、Worker 及取消关闭均通过；Rust/Clippy、原生 3 组、SDK 2 组和 wheel smoke 通过。PyO3 wheel/ABI 审计和 Rust 源码布局检查通过。证据在 build/n10/transport-315.json 与 transport-315t.json。最终 wheel SHA-256：72beb195173fc98423dc9a4d17551ae00b43ca98abf3114b9021d117c97c20ab。本批没有升级 wreq、BoringSSL、C++ 或 ABI，也没有运行 Chrome 或整页性能基准；结论只覆盖本机 Transport 回环验收。

## U0–U7 仅使用 wreq

**生产选择**：[core 清单](../src/rust/core/Cargo.toml) 只使用 [wreq `db2e54eb`](https://github.com/0x676e67/wreq/tree/db2e54ebe13d9d26545f11502cc50e3c16922b29)（该提交自报 0.16.1）。没有 wreq-util、第二套生产后端或旧版本分支。见[网络配置](../docs/NETWORK.md)及[依赖准备](../docs/DEVELOPMENT.md#依赖准备)。

### 依赖与交付

- “最新”指选型时已核对的 main 提交。wreq 固定到完整 `rev`，关闭默认特性，显式启用 `tokio-rt`、`webpki-roots`、`http2`、`gzip`。沿用 Tokio；不启用 wreq 自带 Cookie 存储或系统代理。当前修订未提供内置 WebSocket，本轮不扩展 WS，也不因此新增其他 HTTP 客户端。
- 配套库按[上游锁文件](https://github.com/0x676e67/wreq/blob/db2e54ebe13d9d26545f11502cc50e3c16922b29/Cargo.lock)选择。根 workspace 固定必要的 `[patch.crates-io]`，下游的 patch 不会自动继承。`btls`、`btls-sys`、`tokio-btls` 统一 `bfa08724cc51908c0697129ae73951361ec1a662`，`http2` 用 `ddb99c6db7222b1c3b9c72d1286b22b1dfb32918`，`netty` 用 `921432bf5d3a7531d9764c4c0e81f9e5a29e5d0f`。这些是 wreq 依赖，core 不直接调用 btls 或 BoringSSL FFI。
- Rust 1.100、MSVC x64、Ninja。正式构建提交锁文件，用 `--locked` 和依赖图审计实际修订；不得依赖开发机 `build/` 路径或浮动分支。更新时整组复核，重跑 U4–U6。新版本依赖不符合要求就阻止升级，运行时不做版本探测或回退。

### 状态与调用边界

```mermaid
flowchart TD
    Input[Python Browser / Profile 输入] --> Resolve[Rust TransportConfig 合并及校验]
    Presets[项目自有 TLS 预设数据] --> Resolve
    Resolve --> Frozen[不可变有效配置]
    Frozen --> Client[Profile 首次请求创建 wreq Client]
    Env[Environment] --> Policy[Session 请求策略]
    Requests[导航 / 子资源 / Worker / Fetch / XHR / 宿主请求] --> Policy
    Policy -->|逐跳发送| Client
    Client -->|响应帧与错误| Policy
```

- [Python](../src/pyv8c/network.py) 保留 `Browser(transport=...)`、`new_profile(transport=...)`、`transport`、`transport_capabilities`。字典或 JSON 文件只在创建时读一次；同步与异步共用 [PyO3 入口](../src/rust/pyv8c/src/navigation.rs)。不暴露上游 Builder，不在 Python 合并字段。
- [transport.rs](../src/rust/core/src/transport.rs) 负责解析、继承、冻结和对外快照。`transport/` 下的 `capabilities.rs`、`policy.rs`、`presets.rs` 分别维护后端映射、项目策略和预设。`client.rs` 只将一份最终 `TlsOptions` 交给 wreq，协议上下限也只在其中设置。TLS 1.2 和 1.3 套件分别转换，扩展排序仅限后端已有的扩展。
- [network.rs](../src/rust/core/src/network.rs) 的 Session 继续拥有逐跳策略、Cookie、CORS、重定向、取消和截止时间。请求头来自 Environment 及请求本身，保持 `redirect(Policy::none())`、默认直连和证书链/主机名校验。预设不能修改信任根、请求头、代理或超时。不使用整组 `emulation()` 覆盖请求策略。
- 配置可以共享，Client、池、Cookie 和关闭状态只在同一 Profile 内共享。首次联网延迟创建；环境请求头变更重建 Network 时复用已冻结的传输配置。继续使用现有资源票据和任务租约，关闭拒绝新请求、取消在途请求，迟到结果只释放资源。无新增 C++ 或 ABI 路由。

### 配置与预设

默认省略 `transport` 即可联网。保留 `proxy`、`connect_timeout_ms`、`read_timeout_ms`，高级配置仍用 `tls_profile` 和 `tls`。预设只提供 TLS 默认项，不与 IDL、Environment 或 UA 版本自动联动。`chrome145` 与 `chrome154` 的签名偏好不同，详见[当前预设](../docs/NETWORK-TLS-PRESETS.md)。只收录本地互操作验证过的选项；同名版本不承诺与 Chrome 网络栈等价。用户可直接传 JSON 文件组合已有能力，不必为配置值更新重发 wheel；新增底层能力仍要升级并验证。

**合并顺序**：先按叶子字段合并 Browser 和 Profile 显式输入，Profile 优先。`presets::apply` 根据最终预设和协议范围补齐缺项，再统一校验。Browser 保存显式输入及有效快照，Profile 无覆盖时复用快照。不能把补齐后的 Settings 或 `compact()` 输出当作下一层输入。切换预设时排除旧预设派生值，保留用户明确指定的策略。

| 输入 | 目标语义 |
|---|---|
| 省略字段、空对象 | 继承；`transport=None` 表示本层没有覆盖 |
| `tls_profile: null` | 取消预设，保留显式 TLS 设置 |
| 可清除标量为 `null` | 恢复该项的后端默认；`proxy: null` 明确直连，`ca_pem: null` 恢复默认信任根 |
| 列表为 `[]` | 清除该列表的继承及预设值，恢复后端默认；非空列表整份替换，不追加。两代 cipher 列表独立 |
| `false` | 有效的显式布尔值，不等于缺省 |

Rust 在创建时检查重复键、未知项、类型、协议上下限和跨字段约束；无效组合报完整字段路径，不改变已有对象，不自动丢弃冲突项。公开快照只展示有效策略的副本；能力表、解析器和类型声明保持一致。

```python
from pyv8c import Browser

with Browser(transport={"proxy": "http://127.0.0.1:7890", "connect_timeout_ms": 5000}) as browser:
    inherited = browser.new_profile()
    direct = browser.new_profile(transport={"proxy": None, "read_timeout_ms": 15000})
    # direct 继承 5000 ms 建连预算，独立设置读取预算，不使用代理。
```

### 实施与验收

| 阶段 | 交付与通过条件 | 状态 |
|---|---|---|
| U0 | 独立工程只使用最新 wreq，核对实际依赖、原生链接和本机 HTTPS 回环 | 已完成 |
| U1 | 隔离副本编译当前 core，验证根 patch、工具链、BoringSSL 准备、全新缓存构建与增量复建；列出必要的源码改动 | 已完成 |
| U2 | 实现显式输入与快照，验证覆盖、切换、清除、出错原子性及多 Profile 隔离；同步 Python 类型 | 已完成 |
| U3 | 在隔离候选中接入单一 Client 构造入口与项目预设；验证 TLS 1.3 可独立设置、信任根与协议上下限只有一个来源 | 已完成 |
| U4 | 用本地页面和服务验证证书/主机名拒绝、HTTP/2、gzip、代理 CONNECT、连接池隔离及取消关闭；覆盖慢消费者、停顿响应帧和绝对截止时间。串行对照 Chrome 145/154 的可观察行为 | 已完成 |
| U5 | 将通过验证的修订和适配一次切入生产，移除 rc.31 专用逻辑。Rust、原生和 SDK 增量验收，同一 wheel 跑 Python 3.15/3.15t 全量及 ABI 审计 | 已完成 |
| U6 | 与 N10 同机交替复测整页吞吐、CPU、P95、内存、关闭释放、构建耗时与 wheel 体积，不重录基线 | 已完成 |
| U7 | 审计生产依赖和交付包，不含 wreq-util 或重复网络栈，更新使用文档、能力边界和升级步骤 | 已完成 |

### U0 Windows 独立验证结果

本机 `build/u0/only` 使用上述六个库对应的固定 Git 源码、独立清单、锁文件和目标目录，应用仅直接依赖 wreq 和 Tokio。Rust 1.100.0 / MSVC x64 下 `cargo build --release --locked --offline` 用时 61 秒（已备好源码及依赖，空目标目录）。`cargo metadata` 确认每个配套包各一份，`wreq-util` 为零。验证时原生产工程和旧探针的 12 份 Cargo 文件摘要未变。

- BoringSSL 子模块是 `427ec40cc8edc545253289232e885708c409e5ea`。完整下载中断后，对该提交用 Git HTTP/1.1 单独浅拉，核对上游 tree 和 `git fsck --strict`。Windows 默认复制源码曾报 OS error 5，改用 `git checkout-index` 导出独立工作副本，`BORING_BSSL_SOURCE_PATH` 交给 btls-sys 按原流程打补丁并编译。该目录会被修改，不能在不同构建之间共用。U1 已在空 Cargo 缓存中复验。
- 复用 [本地服务](../tools/network-probe/transport.cjs)，未信任临时证书时连接失败；显式信任后，TLS 1.3 两次请求复用连接 1，TLS 1.2 服务使用连接 2。三次均协商 `h2`、返回 HTTP 200 并成功解压 gzip。记录：`build/u0/only/result.json`。这是独立客户端验收，尚未验证生产 wheel、Profile 隔离或完整浏览器行为。
- 先前两套含 wreq-util 的实验只验证了客户端构造，资料保留在 `build/u0/latest` 和 `build/u0/pinned100`，不作为本方案的依赖或验收依据。

### U1–U5 实现与验证

- **构建。** 原 core 直接换依赖时，唯一的 wreq 编译错误来自旧版 `preserve_tls13_cipher_list`。已移除该分支，使用独立的两代套件配置。Rust 1.100 的严格检查还要求把两处定长分块读取改成数组切片，把一个原子计数器调用改为 `try_update`；内存序、溢出及输入长度处理不变。没有修改 C++、ABI、IDL 或环境档案。
- **Windows。** [准备脚本](../tools/fetch_rust.py)在临时 Git 仓库浅拉指定提交，只给下载的子进程设置镜像。全新 Cargo 缓存与空目标目录完成离线候选编译和 11 项测试，含直接消费响应帧的补测。Windows 复制整个 BoringSSL 子模块可能在文档文件处报错误 5。[构建脚本](../tools/boringssl.py)校对 btls-sys HEAD 和 gitlink，导出独立源树，保留上游补丁和编译选项，检查并缓存两个静态库及头文件。根工作区构建均使用锁文件和离线模式。
- **配置。** [Rust 入口](../src/rust/core/src/transport.rs)保留显式输入及最终快照，预设只填省略的字段。回归覆盖跨 Profile 继承、切换及撤销预设、空列表、显式 false、无效合并的原子性。单独指定 TLS 1.3 套件可正常协商，在允许 TLS 1.2 时也能连接只支持 1.2 的本地服务。证书、主机名及协议不兼容仍拒绝，HTTP 和 HTTPS 代理、CONNECT、同 Profile 连接复用及不同 Profile 隔离均通过。
- **交付。** 通过 Clippy、28 项 Rust 测试、3 项原生测试、2 项 SDK 测试。Python 3.15、3.15t 各通过 25 项公开 API 测试，GIL 分别开启和关闭。两种解释器加载同一份 `_pyv8c.pyd`，PyO3 审计核对了 30 个 wheel 文件及 203 个 SDK 源清单项。wheel SHA-256：`a75b80a96c261b1f85e880ec73792d93a34fd32ab45c310894b95ce876c61df8`。
- **Chrome。** 本机 Chrome 145.0.7632.162 / 154.0.8030.0（896 / 917 个接口）串行采集，两个 ABI 的 off、bindings、deep 共 12 组对照通过。另用同一份本地 HTTPS 服务做 2 个 Chrome 版本 × 2 个 ABI × 2 个 TLS 版本的 8 组检查。主文档、Fetch、XHR、Worker 的 TLS 版本和 HTTP/2 一致，gzip 解压成功，UA 分别与各自环境一致。Chrome 只在测试进程信任本次临时证书的公钥，生产客户端单独验证证书错误路径。观测范围不包含逐字节的握手等价性。

### U6 整页复测

升级前使用切换时保存的 N10 产物（SHA-256 前缀 `047fa279a354`，包含预设，区别于 N10 初次报告的 `72beb195`）。升级后使用上面的生产 wheel。每次启动校验实际加载的扩展与清单。单进程、1 个 Browser、4 个 Profile、64 个 Page，本地 HTTP/1.1 文档加两个脚本，每页预热两次，5 轮 × 每页 4 次正式导航并校验计算结果。每个组合取 4 个独立进程的中位数，正反交替；16 个进程共校验 67,584 个请求。运行内存为各轮结束的私有内存中位数，非峰值。

| 解释器 / 产物 | 建页 ms/页 | 吞吐 页/s | CPU ms/页 | P95 ms | 运行 MiB | 关闭后 250 ms MiB |
|---|---:|---:|---:|---:|---:|---:|
| 3.15 N10 | 8.26 | 787.52 | 17.74 | 148.43 | 1177.65 | 52.37 |
| 3.15 U5 | 8.32 | 789.29 | 17.59 | 153.27 | 1169.71 | 52.69 |
| 3.15t N10 | 8.48 | 759.23 | 18.42 | 165.76 | 1460.22 | 177.80 |
| 3.15t U5 | 8.17 | 774.79 | 18.16 | 159.65 | 1319.30 | 168.95 |

3.15 吞吐 +0.23%，P95 +3.26%；3.15t 吞吐 +2.05%，P95 −3.69%。每页 CPU 分别 −0.83% 和 −1.42%。不同进程结果有重叠，前后还包含 Rust 工具链变化。仅报告本机观测，不能据此推断 TLS 握手速度或普遍性能收益。

**关闭与释放。** 64 页实验中，关闭 250 ms 后相对进程初始状态，四个组合的中位数均为 +3 线程、+12 句柄。另在同一进程做 5 轮 Browser 创建和关闭（4 Profile、16 页），4 个组合每次关闭后均未检出 `pyv8c-http`、`pyv8c-page` 线程。额外线程为 asyncio 和 `pyv8c-close` 工作池；事件循环退出后只保留一个关闭池线程。服务端确认操作取消、Page 和 Profile 关闭均断开在途请求。3.15t 的进程私有内存仍高于 3.15，数据不能证明所有堆内存均已返还系统。

**构建与体积。** 同机、离线、8 个编译任务、每版独立空 target，计时包含 release 下的 core 编译和测试。旧清单和锁文件按升级前摘要核对。N10（Rust 1.97.1，8 项）冷 / 热 116.53 / 0.65 秒，U5（Rust 1.100.0，10 项）129.60 / 0.80 秒，其中 BoringSSL 准备 77.49 / 0.34 秒。单次测量，冷构建多 13.07 秒。复用 `build/runtime-ninja` 后完整 `build.ps1 -Wheel` 热验收 17.76 秒，另跑双 ABI 公开 API 全量 13.86 秒。wheel 从 21.38 增至 21.50 MiB（+121,851 字节），扩展从 6.95 增至 7.19 MiB。

### U7 依赖与交付审计

[布局检查](../tools/check_layout.py)核对解析后的工作区依赖，不只读清单。wreq、http2、netty 各一份，btls、btls-sys、tokio-btls 各一份且同源同修订，wreq-util 为零；仅启用上述四项 wreq 特性。wheel 只含一个 Python 扩展和一个引擎 DLL，没有额外 TLS DLL。独立的 `tools/network-probe/Cargo.toml` 留作历史实验，不进根工作区或 wheel。

双版本预设均经实际握手验证，能分别连接本地 TLS 1.3、仅 1.2 的服务。配置 200 ms 时，建连及停顿响应头、正文的失败用时 204–217 ms；持续收到帧可完成，操作绝对截止时间仍生效。该范围不包括 WebSocket 或完整 Chrome 网络行为。

本机记录在 `build/u1-u7/`：`cold-fetch.log`、`first-test.log`、`build-pair.json`、`hotFull.log`、`python.log`、`transport-315*.json`、`compare.log`；`bench/` 下的 `transport-comparison.json`、`images.json`、`nav-summary.json` 和 `retirement-*.json` 记录对照、产物及资源样本。冷下载时 Git 曾提示浅仓库引用未更新；撤去临时镜像后，锁定的对象仍可离线读取、校验和构建。缓存只用于锁定版本，不提供完整上游历史。

## T1–T9 TLS 协议能力与互操作

本轮只实施 T1–T4。保持 U7 锁定的 wreq、btls 与 BoringSSL 修订和既有 Transport、Profile、Session 所有权。Python 负责公开类型和传入配置；Rust 校验并冻结有效策略，首次联网才构造 Client。证书链与主机名校验保持开启，不为追求与某次采样相同而启用旧式 TLS 套件。分别记录本端声明、对端选择、实际处理结果和错误路径。

| 阶段 | 交付与验收 | 状态 |
|---|---|---|
| T1 | 将后端可表达能力、项目允许范围、版本预设与有效配置分开。校验不同 Profile 覆盖、清除和出错原子性 | 已完成 |
| T2 | 细化算法组合校验，区分一般 GREASE、签名算法 GREASE、扩展排列和扩展功能。显式输入优先，保持现有安全套件范围 | 已完成 |
| T3 | 使用真实 ML-DSA 证书和仅允许对应签名的 TLS 1.3 本地服务，验证三种算法、信任失败与普通证书回归；不混淆签名与验签策略 | 已完成（服务端认证） |
| T4 | 通过 wreq 的证书编解码器接入 RFC 8879 Brotli，限制解压输出。验证压缩证书、普通证书、损坏数据和长度错误 | 已完成 |
| T5 | 分开管理 OCSP/SCT 请求、响应获取及实际验证；核实握手期验证入口，覆盖缺失、过期和非法响应 | 待实施 |
| T6 | 使 Trust Anchor ID 元数据与有效根库同源，处理根库覆盖、更新和缺失映射，验证服务端选链与受控重试 | 待实施 |
| T7 | 将 ALPS 对端设置交给 HTTP/2 会话校验和应用，验证协商、非法设置及普通 ALPN 回退，评估 wreq 接口缺口 | 待实施 |
| T8 | 评估 DNS HTTPS 记录、逐端点 ECH 配置、接受状态与认证重试。复用截止时间和取消机制，禁止重复提交请求 | 待实施 |
| T9 | 完成全链路能力审计、双 ABI 全量、匹配版本 Chrome 对照及性能和关闭释放复测，明确未实现项 | 待实施 |

### T1–T4 验收

- **配置与边界。** [Rust 快照](../src/rust/core/src/transport.rs)保留显式字段，新 Profile 重新按最终预设补缺。分离 `grease`、`grease_sigalgs`、`permute_extensions`、`extension_order` 和 `certificate_compression`；排序不启用扩展。显式顺序与显式随机排列冲突时在创建阶段报错。两种预设在 TLS 1.2 下不派生 ML-DSA 和证书压缩。保持 wreq `db2e54eb`、btls `bfa08724`、BoringSSL `427ec40c`，相对 U7 锁文件只新增 Brotli 及其三项依赖，许可证随 wheel 分发。
- **签名。** [本地服务](../tools/network-probe/verify_mldsa.py)使用 OpenSSL 3.5.9、临时 CA 和独立叶证书。`chrome154` 与 Chrome 154 在三种单算法服务上分别完成 `CertificateVerify` 0x0904、0x0905、0x0906 并返回 HTTP 200；`chrome145` 与 Chrome 145 均因无共同签名算法被拒。两版 RSA-PSS 正常。wreq 目前共用签名与验签偏好，未验证客户端证书认证。
- **证书。** [RFC 8879 编解码器](../src/rust/core/src/transport/certificate.rs)限制解压输出为 100 KiB，拒绝截断、尾随及超限数据，btls 校验声明长度。[独立回环服务](../tools/network-probe/verify_certificate.py)记录握手类型 25、Brotli 编号 2；清除配置或对端未启用时使用普通证书（11）。两版 Chrome 和两种 Python 模式遇到截断、解压偏短、偏长均回送 `decode_error`（50）。按服务端握手记录判断；单次服务结束后 Chrome 重试的网络错误不作为证据。
- **Windows 复测。** 最初 3.15t 的 200 次签名场景中有 4 次 ML-DSA-87 不受信证书的具体警报被 TCP 重置遮蔽。拒绝用例改由 OpenSSL 将完整记录发送至 `CertificateVerify`，在发出 `Finished` 前要求收到预期的未知 CA 或错误主机名警报。成功路径仍执行完整握手。两种模式各重跑 200 次全部通过，不把超时或断连计为通过。
- **增量构建。** 复用 `build/runtime-ninja`，最后一次 `build.ps1 -Repeat 1 -Wheel` 约 45.36 秒（不含后续独立测试）。Clippy、Rust 30、原生 3、SDK 2 全通过。3.15 和 3.15t 使用同一 `_pyv8c.pyd`，各通过 pytest 25、签名与证书链 23、压缩证书 8 和通用网络回环。PyO3、源码布局、依赖图与 Ruff 检查通过。wheel SHA-256：`041332f62c45397598e55fa4206943d8041a7c3fdee712bfc29ea1dce9b3f127`。
- **Chrome 对照。** 本机 145.0.7632.162 和 154.0.8030.0，双 ABI 的 off / bindings / deep 共 12 组，TLS 1.2/1.3 页面网络共 8 组。另对 3.15 和 Chrome 分别按版本、域名与 IP 采样，共 48 次成功首握手；剔除随机保留值后签名列表与顺序分别一致（8 / 11 项），签名 GREASE 只在 154 出现，两版均协商 HTTP/2 并声明 Brotli。Chrome 测试进程仅对临时测试公钥设置例外，不据此判断系统根库；pyv8c 独立验证了拒绝路径。未覆盖 T5–T9，未声明整个 ClientHello 相同。

复现命令见 [TLS 本地验证](../docs/NETWORK-TLS-PRESETS.md#本地-https-互操作验证)。本机汇总 `build/t1-t4/verification.json`；对应 `chrome-handshakes.json`、`chrome145-negative.json`、`145/`、`154/`、`mldsa/`、`cert/` 和 `transport-comparison.json` 保存协议证据。

## W0 已完成：普通 DOM 成员调用协议

- [Web 领域](../src/rust/web/src/service.rs)声明参数与返回值。[链接器](../src/rust/bindings/src/plan/parameters.rs)核对动态 IDL 的签名、可选性、重载、默认值和字典形状，生成只读参数表。外部 Host SDK ABI 保持 16，IDL 归档不变。
- [V8 转换](../src/cpp/bridge/service.cpp)先检查接收者和最少实参，再从左到右转换。支持字符串、可空字符串、节点、可空节点、可选布尔和字符串、单个默认 false 的布尔字典字段、节点或字符串变参。前四项用栈内存，超出时按需分配。转换可以重入 JS，失败保留原始抛出值，不执行后续写入。[Rust 会话](../src/rust/bindings/src/service.rs)验证参数标签、节点句柄和文档身份后才借用树。
- 验证成员：`Node.contains/isSameNode/getRootNode`、`Element.toggleAttribute`、`DOMException` 构造和 `name/message/code`。修正 `textContent = null`、非法属性名和重复派发同一事件的错误行为。调用方的 JS 转换失败和领域返回的 DOMException 走不同通道。异常原型来自方法所在 Realm，返回节点身份来自接收者所属文档。
- 范围：先支持普通 HTML 与 light DOM。读取 `composed` 但没有 ShadowRoot 穿透行为。变参测试覆盖六个混合实参。`append`、`insertBefore` 已在 W1 实现，`setAttributeNS` 仍只验证签名。暂不覆盖完整 Web IDL 类型、全部重载、Trusted Types、孤立 UTF-16 代理项无损处理和异常堆栈保真。

### W0 验收

- 复用 `build/runtime-ninja`，Rust 工作区 10 项、原生 3 项、SDK 2 项通过。单份 wheel 在 Python 3.15 和 3.15t 各通过 14 项 pytest 及 wheel 验收，布局与 PyO3 审计通过。
- [同页探针](../tools/compare_chrome.py)对照 Chrome 145.0.7632.162（896 个接口）与 154.0.8030.0（917 个接口），每版两种解释器分别跑关闭 Trace、bindings、deep，12 组全部一致。[原生测试](../src/tests/bindings.cpp)另验双 Realm 的文档归属、包装器身份、异常原型及变参转换。
- `tools.idl.audit` 逐项对比两版各新增 8 个 rust_service 动作（31 → 39），其余路由不变。证据保存在本机 `build/runtime-ninja/w0/` 的 build.log、python.log、两个版本的 JSON 与 parity/ 中。

## W1 已完成：动态 DOM

- **一棵活动树。** [文档解析](../src/rust/core/src/document.rs)沿用 scraper / html5ever，保留命名空间。初始快照通过预序、引用校验后，[Arena](../src/rust/web/src/tree/arena.rs) 接管节点。会话内 `NodeId` 由槽位和代次组成，文档本身也是节点。父节点、位置与有序子列表决定当前树序，文档根、head、body 都按当前关系读取。
- **创建和变更。** [创建](../src/rust/web/src/tree/create.rs)支持普通 HTML 元素、基本命名空间、Text、Comment、DocumentFragment 和 `createHTMLDocument`。[变更入口](../src/rust/web/src/tree/mutation.rs)统一处理插入、同父重排、移除、替换、片段展开、字符串转文本、重复实参和文档层级检查。参数转换可执行用户 JS，转换后重新校验；保留转换本身已造成的副作用。结构、属性和文本有独立版本，子列表变更点保留前后兄弟和增删信息，供变更观察使用。
- **克隆和收养。** `cloneNode`、`importNode` 创建新身份，不复制 expando 或监听器。克隆文档不继承页面 Cookie。收养和跨文档插入更新整棵子树的文档归属，保留已暴露包装器的 Realm、身份和监听器。145 的布尔入参和 154 的 `ImportNodeOptions.selfOnly` 由[签名链接](../src/rust/bindings/src/plan/parameters.rs)区分。
- **释放。** [Rust 可达关系](../src/rust/bindings/src/service/graph.rs)记录对象句柄、节点、集合和组件根的关系；[V8 堆内引用](../src/cpp/bridge/links.cpp)维持可观察身份。脱离子树可由子孙或集合保活，最后一条引用消失后弱回调释放根。重用槽位拒绝过期代次；未暴露且无根引用的节点在变更结束时回收。

## W2 已完成：选择器与集合

- **匹配器。** 直接依赖锁文件已有的 `selectors 0.41.0`、`cssparser 0.38.0` 和 `precomputed-hash`，未升级依赖。[ElementRef](../src/rust/web/src/tree/selector.rs)直接借用活动树。每次调用共用一次解析和匹配缓存，不保留跨变更的内部指针。Document、Element 和 DocumentFragment 的查询按树序返回，`matches` 与 `closest` 以原接收者为作用域。
- **语法和状态。** 支持常用组合器、属性、`:scope`、`:is`、`:where`、`:not`、`:has`、`:nth-child(... of ...)` 等；常见伪元素不返回 DOM 节点。对两版 Chrome 不接受的属性选择器 `s` 标志，严格选择器报 SyntaxError，宽容列表只舍弃非法分支。[表单状态](../src/rust/web/src/tree/forms.rs)由属性和伪类共用，覆盖复选、单选互斥、选中项和禁用继承等。
- **集合。** [Collection](../src/rust/web/src/tree/collection.rs) 区分每次新建的静态 `querySelectorAll`、实时 `childNodes` / `children` 和按标签、命名空间、class、name 筛选的实时集合。静态列表只保存节点身份及其当前根的保活关系；根改变时先建立完整的新引用集合再发布。实时列表按结构与相关属性版本刷新。`item` 越界返回 null，索引越界返回 undefined。
- **桥接。** Host SDK 仍为 16，IDL 归档不变。Rust 按 IDL 校验集合处理器，决定成员、名称和版本差异。[V8 拦截器](../src/cpp/bridge/indexed.cpp)处理特殊属性与枚举，和 deep Trace 复用同一入口；迭代沿用数组内建。

### W1、W2 验收

- 增量复用 `build/runtime-ninja`：Rust 工作区 11 项、原生 3 项、SDK 2 项通过。单份 wheel 在 Python 3.15、3.15t 各通过 14 项 pytest 与 wheel 验收，布局和 PyO3 审计通过。双版本[原生测试](../src/tests/bindings.cpp)各重复 5 轮，覆盖双 Realm 收养、仅保留子节点、仅保留静态列表、64 个脱离根重新挂载及强制 GC。导航换文档见 [wheel 验收](../src/tests/wheel.py)。
- [同页对照](../tools/compare_chrome.py)：Chrome 145.0.7632.162 与 154.0.8030.0 × 两种解释器 × Trace 关闭、bindings、deep，12 组一致。另在 3.15t 每版补测 24 项，两版均无差异。两版相对 W0 各有 149 个动作由占位转入 Rust 服务，其他路由未变，详见[覆盖清单](../docs/WEB-API-BRIDGE-COVERAGE.md)。
- 使用 [整页基准](../tools/bench_navigation.py) 的本地服务与 worker，每种解释器一个进程，1 个 Browser、4 个 Profile、64 页，预热两次后 5 轮，每轮每页导航 4 次。各校验 4224 次请求。动态建树另测每次创建 128 个元素、收养 64 个、重新插入和查询；6 次文档导航各执行 10 次，首轮预热。以下为本次观测，未做与旧版本的配对比较。

| Python | 整页吞吐（页/s） | 整页 P95（ms） | CPU（ms/页） | 运行中 / 关闭后私有内存（MiB） | 动态操作中位 / P95（ms） |
|---|---:|---:|---:|---:|---:|
| 3.15 | 718.33 | 167.73 | 19.12 | 1258.32 / 48.73 | 2.16 / 2.95 |
| 3.15t | 708.60 | 167.75 | 18.97 | 1471.41 / 174.86 | 2.12 / 2.86 |

本地证据：`build/runtime-ninja/w12/` 下的 build.log、python.log、parity/、extra-*.json、routes-*.json、nav-*.json 和 dynamic-*.json。运行中内存取各轮结束时的中位数。

**边界。** 当前覆盖普通 light DOM 和同一 Isolate 内的文档。基本命名空间和常用 SVG 标签不等于完整 SVG、命名空间属性或 XML DOM。自定义元素升级、Shadow DOM、完整表单约束、用户交互状态和全部 CSS 选择器未覆盖。动态脚本和 iframe 导航属 W7。

## W3 已完成 · 定时器与时间基准

- [Rust 定时器](../src/rust/web/src/timers.rs)按 Realm 隔离。到期时间相同按入队顺序执行，两种定时器共享正整数 ID 和取消入口。第七次嵌套起最少 4 ms，重复任务按原节拍跳过错过的周期。长回调最多留下一个待执行的过期任务。
- [页面 owner](../src/rust/host-client/src/owner.rs)等待原消息通道和最近截止时间，宿主任务与已到期定时器交替获得执行机会。每次只执行一个回调，独立票据复用平台 watchdog，预算 30 秒。普通回调异常记录到 stderr，未取消的 interval 继续运行。V8 终止时撤销当前 interval，跳过尚未开始的检查点。关闭中断活跃 JS 并解除等待。
- [V8 回调](../src/cpp/bridge/tasks.cpp)在所属 Context 中保存，支持函数、附加参数和字符串。Promise 与 queueMicrotask 排空后再结束当前嵌套层。新文档提交时释放旧定时器，提交前取消或请求失败保留原页面。保留旧 Context 时也解除回调引用。
- [Performance](../src/rust/web/src/timing.rs)提供同一 Window 的稳定对象、`now()` 和 `timeOrigin`。普通上下文采用 100 微秒量化，导航从提交给调度器时计时，包含网络等待。未实现后台节流、渲染帧、Performance Timeline 或跨源隔离的高精度策略。

### W3 验收

- 增量复用 `build/runtime-ninja`。Rust 工作区 14 项、原生 3 项、SDK 2 项通过。单份 wheel 在 3.15、3.15t 各通过 15 项 pytest 和 wheel 验收，Clippy、Ruff、布局与 PyO3 审计通过。
- 本机 Chrome 145.0.7632.162、154.0.8030.0 与两种解释器、Trace 关闭 / bindings / deep 的 12 组[本地对照](../tools/compare_chrome.py)一致。Promise 续排保留嵌套层级，先排空当前回调的微任务再执行下个定时器。每版恰有 7 个占位转入 Rust，见[覆盖清单](../docs/WEB-API-BRIDGE-COVERAGE.md)。
- [导航测试](../src/tests/wheel.py)用旧文档定时器释放本地 HTTP 重定向，验证新页面计时覆盖等待过程。另在两种解释器内分别预热后重复 5 轮，覆盖导航失败、回调异常、2,000 个远期任务取消与关闭、无限 JS 回调中断和宿主并发提交。各轮关闭后均为 21 个线程、171 个句柄，与预热后相同。关闭后私有内存从预热到末轮分别为 38.33 → 39.27 MiB 和 90.80 → 92.69 MiB。[原生测试](../src/tests/effects.h)在旧 Context 仍有强引用时强制 GC，验证定时器参数已释放。
- 两种解释器另测真实 watchdog。同一个 interval 第一次回调抛出普通异常，第二次进入无限循环。两次实验均在 30.01 秒后恢复，后续 timeout 和 evaluate 成功，interval 执行计数保持为 2。30 秒是当前宿主的单次回调保护预算。
- [整页复测](../tools/bench_navigation.py)沿用 W2 的 64 页、4 个 Profile、5 轮本地场景，每种解释器校验 4,224 次请求。以下为单次复测，未作配对归因。

| Python | 建页 ms/页 | 页/s | P95 ms | CPU ms/页 | 运行中 / 关闭后私有内存 MiB |
|---|---:|---:|---:|---:|---:|
| 3.15 | 9.01 | 720.54 | 163.83 | 19.23 | 1211.23 / 50.78 |
| 3.15t | 8.90 | 696.51 | 176.40 | 19.35 | 1210.33 / 158.30 |

## W4 已完成 · DOM 事件与变更观察

- [事件派发](../src/rust/web/src/events.rs)复用 EventTarget。Rust 按派发开始时的树冻结路径，依次执行捕获、目标和可选的冒泡。捕获期间移动节点，本次仍沿原路径冒泡，下次才走新路径。支持 Event、CustomEvent、监听器增删与嵌套派发、取消和停止传播。
- [树变更](../src/rust/web/src/tree/records.rs)按需记录子列表、属性和字符数据。[观察者](../src/rust/web/src/observers.rs)按过滤条件、旧值选项和子树关系合并通知，移出的子树在交付前仍可被观察。`takeRecords()` 同步取走记录，`disconnect()` 丢弃待取记录并解除注册。静态节点列表在移动后保留原节点身份。
- [V8 桥接](../src/cpp/bridge/observers.cpp)按 Realm 把通知投入现有微任务队列。宿主终止 JS 时，V8 可能丢弃尚未执行的通知。owner 恢复时同步清理未交付批次与临时注册，保留已发生的 DOM 修改和正常注册，下一次修改可以重新排队。导航提交和关闭则断开旧文档观察并解除回调引用。
- 范围为普通 light DOM 和已接入的树变更入口。未覆盖 Shadow DOM 重定向与穿透、完整 UI 事件族、命名空间属性或同一 Agent 跨 Realm 的全局通知顺序。

### W4 验收

- 增量复用 `build/runtime-ninja`。Rust 工作区 15 项、原生 3 项、SDK 2 项通过。单份 wheel 在 3.15、3.15t 各通过 16 项 pytest 和 wheel 验收。Clippy、Ruff、布局和 PyO3 审计通过。两版各有 17 个动作从占位转为 Rust 行为，见[覆盖清单](../docs/WEB-API-BRIDGE-COVERAGE.md)。
- 本机 Chrome 145.0.7632.162、154.0.8030.0 × 两种解释器 × Trace 关闭 / bindings / deep 的 12 组[同页对照](../tools/compare_chrome.py)全部一致。另验证多观察者重入、脱离子树后的修改、DocumentFragment、非法选项和事件属性写入。先排 Promise、再移动节点、最后调用 `queueMicrotask` 时，同步事件先结束，随后依次看到 Promise、移除和插入记录、末尾微任务。
- [宿主测试](../src/tests/wheel.py)用同步信号触发取消、导航和关闭，确认旧通知不再执行、同页恢复后仅收到新变更。[原生 GC 测试](../src/tests/bindings.cpp)验证跨 Realm 移除的节点在记录可达时保持身份，释放记录后可被回收。
- 每种解释器预热后重复 5 轮，每轮 10 次导航、每个文档 16 个观察者各 20 条记录，核对 3,200 条。每轮关闭后均为 20 个线程、130 个句柄，与预热后相同。预热后至末轮的私有内存分别为 38.00 → 39.27 MiB、83.37 → 84.51 MiB。
- [整页复测](../tools/bench_navigation.py)沿用 1 个 Browser、4 个 Profile、64 页、预热 2 次和 5 轮每页 4 次导航。每种解释器校验 4,224 个请求。运行中内存取轮末中位数。吞吐较 W3 单次记录分别低 2.6% 和 4.0%，未交替配对，不能据此归因于 W4。

| Python | 建页 ms/页 | 页/s | P95 ms | CPU ms/页 | 运行中 / 关闭后私有内存 MiB |
|---|---:|---:|---:|---:|---:|
| 3.15 | 9.28 | 702.02 | 159.55 | 19.52 | 1227.00 / 48.16 |
| 3.15t | 9.72 | 668.36 | 171.94 | 19.41 | 1285.59 / 168.04 |

## W5 已完成 · 数据对象与克隆

- [URL 和参数列表](../src/rust/web/src/values.rs)使用 `url` 和 `form_urlencoded`，支持相对解析、静态解析、双向更新、可选参数和实时遍历。读取记录时按顺序复查属性是否仍存在且可枚举。URL 由 V8 私有引用保活其参数列表，列表也可以独立存活。
- [Blob/File](../src/rust/web/src/binary.rs)支持混合字节视图、文本、已有 Blob、类型与时间信息、切片和 Promise 读取。字典按 Web IDL 顺序转换，非法 endings 立即中断。Blob URL 由创建文档登记，撤销和退役释放引用。W6 接入实际网络消费。
- [编解码](../src/rust/web/src/encoding.rs)使用 `encoding_rs` 和 `base64`，支持 TextEncoder、encodeInto、流式 TextDecoder、fatal、BOM、atob 和 btoa。
- [结构化克隆](../src/cpp/bridge/clone.cpp)复用 V8 序列化，保留循环、重复引用、Map、Date 和共享视图。Rust 负责 Blob、File、DOMException、DOMPoint 和 DOMRect（含只读类型）快照。重复、已分离或非法 transfer 失败不分离其他缓冲区。序列化后复核 getter 引起的嵌套分离，不重复读取属性。
- [数据绑定](../src/rust/bindings/src/data.rs)替换事件通道中的字符串构造原型。两版各有 56 个原占位动作获得实现，11 个已有动作改道。未实现 Streams、跨文档 Blob URL 共享、跨源隔离共享缓冲区或 MessagePort 转移。详见[覆盖清单](../docs/WEB-API-BRIDGE-COVERAGE.md)。

### W5 验收

- 复用 `build/runtime-ninja` 增量构建。Rust 工作区 16 项、原生 3 项、SDK 2 项通过。相同 wheel 在 3.15、3.15t 各通过 17 项 pytest 和 wheel 验收。Clippy、Ruff、布局与 PyO3 审计通过。
- 本机 Chrome 145.0.7632.162、154.0.8030.0 × 两种解释器 × Trace 关闭 / bindings / deep 的 12 组[同页对照](../tools/compare_chrome.py)全部一致。另有 4 组边界对照一致，含记录 getter 删除后续键、非法字典的读取顺序、已分离视图、URL 迭代结束后追加、DOMException 克隆和非法传输。
- [原生测试](../src/tests/bindings.cpp)在两个 Realm 间核对参数列表和文件身份，强制 GC 后原始包装器可回收，已有列表和克隆仍可读。[双解释器回归](../src/tests/wheel.py)覆盖 getter 只执行一次、失败原子性和字节快照。
- 两种解释器分别预热后重复 5 轮，每轮导航 10 次。每次创建 1 MiB File、Blob URL 和克隆，在读取回调执行前中止脚本或关闭页面。未观察到迟到回调，每轮关闭后均为 20 个线程和 130 个句柄。预热到末轮私有内存分别为 37.10 → 39.04 MiB、82.71 → 84.43 MiB。
- [整页复测](../tools/bench_navigation.py)沿用 1 个 Browser、4 个 Profile、64 页、预热 2 次和 5 轮每页 4 次导航。两种解释器各校验 4,224 个 HTTP 请求。运行中私有内存为轮末中位数。与 W4 单次采样相比，3.15t 首次运行中私有内存增加 193.02 MiB，关闭后增加 2.29 MiB。另用两个独立进程复测 3.15t，吞吐分别为 696.81 和 697.32 页/s，运行中内存分别为 1339.12 和 1333.66 MiB，关闭后为 163.22 和 166.38 MiB。首轮增幅没有稳定复现，后两轮仍比 W4 单次记录高约 48–54 MiB，尚未配对确认原因。

| Python | 建页 ms/页 | 页/s | P95 ms | CPU ms/页 | 运行中 / 关闭后私有内存 MiB |
|---|---:|---:|---:|---:|---:|
| 3.15 | 9.24 | 693.31 | 162.08 | 19.85 | 1283.26 / 50.39 |
| 3.15t | 9.37 | 693.72 | 163.27 | 19.57 | 1478.61 / 170.33 |

## A1–A8 已完成 · W1–W5 架构边界整改

基线为本地提交 `bad7dba`。后续开发先读仓库根目录的 [AGENTS.md](../AGENTS.md)。已有引擎能力足够时，普通成员只改 Rust；新增 V8 能力要说明所有权、调用和释放路径。[布局审计](../tools/check_layout.py)拦截已知违规模式，不能代替行为对照和代码审查。

| 项目 | 完成内容与验证重点 |
|---|---|
| A1 固定差异 | [同页对照](../tools/compare_chrome.py)确认整改前两版 Chrome 的反射均无差异，但 Host 在第二个 DOMContentLoaded 监听器之后才运行第一个监听器的微任务，Blob 读取又早于已排队的微任务。补入行为、异常优先级与版本差异回归。 |
| A2 参数计划 | [数据输入](../src/rust/bindings/src/plan/data.rs)和[事件选项](../src/rust/bindings/src/plan/effects.rs)在 Rust 链接签名、字典、联合、序列和默认值。V8 按计划读取，保留迭代器异常顺序，避免跨 getter 持有失效的缓冲区。按版本验证 TextDecoder 对可调整缓冲区的处理。 |
| A3 任务与 Promise | [Rust 时间线](../src/rust/bindings/src/timing.rs)登记 Blob/File 读取票据，与定时器共用 [owner 唤醒](../src/rust/host-client/src/owner.rs)，一次交付一个任务。[V8](../src/cpp/bridge/tasks.cpp)保活回调与 resolver。验证微任务先于读取、取消、退役和显式覆盖的 Promise 返回契约。 |
| A4 结构化克隆 | [Rust 传输策略](../src/rust/bindings/src/data/transfer.rs)先检查类型和重复身份，序列化后再判断分离状态。[V8](../src/cpp/bridge/clone.cpp)只读一次 getter，接收结果就绪后才提交分离。失败不回滚 getter 自身的副作用。 |
| A5 观察者 | [Rust 观察者](../src/rust/web/src/observers.rs)管理记录队列、通知批次和临时注册。验证回调中取走其他观察者的记录、移除、重新注册和终止恢复。 |
| A6 事件检查点 | [Rust 派发](../src/rust/web/src/events.rs)区分宿主与脚本来源。顶层宿主回调之间运行检查点，同步嵌套派发保留外层 JS 栈。普通异常报告后继续，终止时停止执行。 |
| A7 接收者、集合与回调 | [链接器](../src/rust/bindings/src/plan.rs)决定 DOM 字典、索引和具名属性策略，按 145、154 分别验证 importNode。[PyO3 注册表](../src/rust/pyv8c/src/callbacks.rs)让跨线程闭包仅持回调 ID，调用与释放 Python 对象时不持有注册表锁。 |
| A8 联合验收 | [内部 ABI](../docs/ABI.md)更新至 Engine NR7、Binding Plan 9，公开 Host SDK 保持 16。与 W5 的[操作清单](../docs/WEB-API-BRIDGE-COVERAGE.md)逐项核对，145 的 13,477 项和 154 的 13,886 项均无路由分类变化。 |

### A1–A8 验收

- 复用 `build/runtime-ninja`。Rust 15 项、原生 3 项、SDK 2 项通过。移除依赖旧私有读取表的单测，改由[原生](../src/tests/bindings.cpp)和[宿主](../src/tests/wheel.py)覆盖任务交付、退役与释放。单份 wheel 在 3.15、3.15t 各通过 17 项 pytest，均加载同一份 `_pyv8c.pyd`。格式、Clippy、Ruff、布局与 PyO3 审计通过。
- 本机 Chrome 145.0.7632.162、154.0.8030.0 × 两种解释器 × Trace 关闭 / bindings / deep，12 组反射和行为对照通过。另 8 组参数与回调边界对照通过，包括监听器和观察者抛错各报告一次。
- 两种解释器各预热后跑 5 轮，每轮导航 10 次。每次创建 1 MiB File、Blob URL 和克隆，在读取交付前取消或关闭。未观察到迟到回调，每轮关闭后均回到预热后的 20 个线程、128 个句柄。预热到末轮私有内存分别为 37.28 → 38.88 MiB、83.66 → 84.23 MiB。
- [整页基准](../tools/bench_navigation.py)：单进程、1 个 Browser、4 个 Profile、64 页，预热 2 次，正式 5 轮每轮每页 4 次导航。首轮 3.15t 运行中内存从 1288.78 增至 1534.67 MiB。为复查该波动，按新、旧、旧、新交替复测，8 个进程各校验 4,224 个请求和页面结果。下表为整改前 → 后，每组两个独立进程的均值。P95 按进程分别计算，运行中内存取每个进程的轮末中位数再平均，并非峰值。

| Python | 建页 ms/页 | 页/s | CPU ms/页 | P95 ms | 运行中 MiB | 关闭后 MiB |
|---|---:|---:|---:|---:|---:|---:|
| 3.15 | 9.28 → 9.45 | 706.48 → 714.60 | 19.35 → 19.18 | 158.18 → 159.70 | 1164.14 → 1207.77 | 50.38 → 50.89 |
| 3.15t | 9.41 → 9.19 | 687.89 → 699.14 | 19.89 → 19.74 | 173.13 → 167.85 | 1378.99 → 1246.55 | 167.12 → 162.26 |

吞吐差异均小于 2%。首轮 3.15t 的内存增幅未稳定复现，3.15 运行中内存均值高 43.63 MiB。样本不足以断言稳定的性能或内存收益。监听器选项的 `signal` 已在 W6 接入主动解绑。

## W6 已完成 · 页面网络与主动取消

- [HTTP 对象](../src/rust/web/src/http.rs)持有受保护的 Headers、请求和响应快照，支持实时迭代、克隆、一次性正文消费、文本、JSON、Blob 和二进制视图。Blob URL 在同一文档发起请求时取快照，撤销阻断后续获取。
- [Realm 资源表](../src/rust/bindings/src/data/network.rs)和 [owner](../src/rust/host-client/src/owner/resources.rs)复用原有任务与唤醒机制。Fetch、异步 XHR 与导航共用 Profile 网络会话，按[页面请求策略](../src/rust/core/src/fetch.rs)处理重定向、Cookie、凭据、CORS 预检及响应头暴露。宿主 `page.request()` 保留独立语义。
- [AbortSignal](../src/rust/bindings/src/events/signals.rs)负责派生、超时、主动取消和订阅解绑。[XHR](../src/rust/bindings/src/data/xhr.rs)每次执行事件回调后重新检查代次。导航、关闭或重新 `open()` 后，旧票据不得交付。C++ 按 Rust 计划转换参数、保留 JS 身份并执行 Promise 和事件指令；[内部 ABI](../docs/ABI.md)只传数据与票据，公开 Host SDK 保持 16。
- [路由清单](../docs/WEB-API-BRIDGE-COVERAGE.md#W6-页面网络与取消)：145、154 分别有 103、104 个动作从占位转为 Rust 行为，含 11 个 Promise 动作。两版差异来自 154 的 `Request.isReloadNavigation`。动作数不代表完整规范覆盖。

**范围。** HTTP 正文完整缓冲后交付，单次网络响应上限 32 MiB。暂不支持流式正文、FormData、逐块进度、同步 XHR、上传事件、XML 文档解析或跨 Realm Blob URL 共享。XHR 显式用户名、密码参数不支持；非空 integrity 请求拒绝执行。缓存、Referrer-Policy、混合内容及其他 RequestInit 策略尚未完整实现。文档资源加载与 iframe 见 W7。

### W6 验收

- 复用 `build/runtime-ninja` 增量构建。Rust 16 项、原生 3 项、SDK 2 项通过。单份 wheel 在 3.15 和 3.15t 各通过 18 项 pytest，加载同一份 `_pyv8c.pyd`。格式、Clippy、Ruff、布局与 PyO3 审计通过。
- [本机同页对照](../tools/compare_chrome.py)：Chrome 145.0.7632.162、154.0.8030.0 × 两种解释器 × Trace 关闭 / bindings / deep 共 12 组通过。覆盖反射、请求快照、Cookie、重定向、跨端口预检和凭据、响应过滤、Blob URL、取消、XHR 事件重入以及 JSON、ArrayBuffer 重读身份。
- [取消回归](../tests/python/test_runtime.py)用同步信号确认请求已进入 loader。两种模式各预热后跑 5 轮，每轮 10 次超时、中止、重新 open、导航或关闭，每次再并发读取 6 个网络响应和 6 个 Blob URL。未观察到迟到回调；每轮关闭后分别为 20 线程 / 128 句柄、20 线程 / 129 句柄。预热至末轮私有内存分别为 36.94 → 36.55 MiB、94.00 → 86.62 MiB。

### W6 整页复测

[导航基准](../tools/bench_navigation.py)沿用 A1–A8 的 1 Browser、4 Profile、64 页、预热 2 次、正式 5 轮配置，测量已有页面导航成本。比较 `d73f00e` → W6，分别按新旧旧新、旧新新旧交替，反转两种解释器的先后次序。16 个独立进程各核验 4,224 个请求、页面结果及二进制摘要。每组取 4 个进程的均值，P95 先在进程内计算，运行中内存取各进程轮末中位数再平均。

| Python | 建页 ms/页 | 页/s | CPU ms/页 | P95 ms | 运行中 MiB | 关闭后 MiB |
|---|---:|---:|---:|---:|---:|---:|
| 3.15 | 9.58 → 9.67 | 700.58 → 685.71 | 19.49 → 19.87 | 168.69 → 168.26 | 1207.66 → 1197.66 | 50.23 → 50.92 |
| 3.15t | 9.40 → 9.82 | 697.42 → 650.18 | 19.85 → 20.45 | 171.27 → 178.46 | 1426.56 → 1234.35 | 160.32 → 163.19 |

3.15、3.15t 平均吞吐分别下降 2.12%、6.77%。3.15t 两种顺序分别下降 11.67%、1.83%，每页 CPU 均升高。保留回退记录，幅度和原因仍需单独定位；该基准不衡量 JS Fetch 或 XHR 的吞吐。

## W7 已完成 · 文档加载、经典脚本和 iframe

- [主文档与子文档](../src/rust/core/src/document.rs)使用同一份 HTML 快照格式。[解析游标](../src/rust/web/src/tree/parser.rs)将节点挂载到脚本或 iframe 的插入点，脚本查询看不到后续节点。DOM 变更通过[树的连接、断开和属性通知](../src/rust/web/src/tree/resources.rs)进入同一准备流程，无需注册 MutationObserver。
- [Rust 加载控制器](../src/rust/bindings/src/service/loading.rs)持有每份文档的进度和资源票据。[经典脚本](../src/rust/bindings/src/service/loading/scripts.rs)区分解析阻塞、defer、async、动态有序外链与同步内联。动态脚本的 `async` IDL setter 与内容属性分开维护，内容属性变更不清除 force-async。模块脚本未实现，因此 classic `nomodule` 是本运行时的 fallback 并执行。嵌套执行恢复外层 currentScript，移动或克隆已执行脚本不会重跑。interactive 后等待 defer，再派发 DOMContentLoaded。外链和子文档解除阻塞后进入 complete、load。
- [iframe](../src/rust/bindings/src/service/loading/frames.rs)插入时同步创建初始空文档，支持 srcdoc 优先、相对地址、HTTP(S)、嵌套窗口、父子引用与数字索引。替换文档复用 WindowProxy，移除后结束子树，重插创建新窗口。跨源读取 contentDocument 返回 null，直接读取子窗口 document 抛 SecurityError。
- [owner](../src/rust/host-client/src/owner.rs)等待网络时仍可执行宿主操作。导航从提交至顶层 load 回调结束共用原票据和截止时间。取消使旧请求、解析和成功通知失效；仍挂载的文档可以继续执行后来插入的脚本。[V8 适配器](../src/cpp/bridge/realms.cpp)执行 Rust 下发的 Context、引用、脚本、事件动作。移除旧的宿主脚本、ready、事件逐项调用入口；内部 Engine ABI 为 `0x4e520009`，绑定计划 11，公开 Host SDK 保持 16。
- [覆盖清单](../docs/WEB-API-BRIDGE-COVERAGE.md#W7-文档加载与子窗口)：两版 IDL 分别新增 26 个 Rust 服务动作、14 个事件动作。已有全局引用路由的行为修正不重复计数。

**范围。** [当前实现](../docs/ARCHITECTURE.md#文档加载与子窗口)先缓冲和解析 HTML，再按插入点暴露 DOM。未实现流式解析、document.write、模块脚本、HTML 内联事件属性、完整 CSP/MIME 和 sandbox、站点隔离或跨窗口消息。iframe 共享页面的 owner、Isolate 和微任务队列。样式和布局见 W8。

### W7 验收

- 复用 `build/runtime-ninja` 增量编译。Rust 16 项、原生 3 项、SDK 2 项通过。单份 wheel 在 Python 3.15 和 3.15t 各通过 19 项 pytest（3.07 s / 3.26 s），两种模式使用同一份 `_pyv8c.pyd`。Clippy、Ruff、格式、布局和 PyO3 审计通过。
- [本机同页对照](../tools/compare_chrome.py)：Chrome 145.0.7632.162、154.0.8030.0 × 两种解释器 × Trace 关闭 / bindings / deep 共 12 组通过。除 896 / 917 个接口反射外，覆盖解析进度、嵌套脚本、微任务、外链成功和失败、父子加载顺序、子文档替换、跨端口访问及移除重插。
- [宿主回归](../tests/python/test_runtime.py)以同步信号确认请求进入 loader，再导航、移除或关闭；另验证解析脚本超时后旧流程停下、新动态脚本仍可执行。[原生回归](../src/tests/bindings.cpp)验证子窗口身份、沙箱安全异常和移除后的 GC。
- 两种解释器各预热后执行 5 轮子脚本无限循环期间超时、导航、关闭，以及子页自移除和再次建页。未观察到旧脚本续跑或错误的加载成功。各轮关闭后分别为 20 线程 / 127 句柄、20 线程 / 128 句柄；预热至末轮私有内存分别为 37.02 → 38.00 MiB、112.41 → 84.12 MiB。

### W7 整页复测

[导航基准](../tools/bench_navigation.py)使用 1 个 Browser、4 个 Profile、64 个 Page，每页预热 2 次，正式 5 轮、每轮每页导航 4 次。按新旧旧新交替比较 W6（`6b067d3`）→ W7，8 个进程各校验二进制摘要、4,224 个请求及页面计算结果。表内每组取两进程均值；P95 在各进程内计算，运行中内存取各轮末中位数后再平均。

| Python | 建页 ms/页 | 页/s | CPU ms/页 | P95 ms | 运行中 MiB | 关闭后 MiB |
|---|---:|---:|---:|---:|---:|---:|
| 3.15 | 9.87 → 9.92 | 675.16 → 676.75 | 20.12 → 20.72 | 165.65 → 166.21 | 1137.30 → 1119.13 | 49.41 → 50.97 |
| 3.15t | 10.57 → 9.70 | 684.99 → 658.65 | 20.09 → 21.23 | 176.04 → 171.08 | 1379.72 → 1255.42 | 159.46 → 163.23 |

本次 3.15 吞吐变化 +0.24%，3.15t 下降 3.84%；每页 CPU 分别增加 2.97%、5.71%。这套页面包含阻塞和 defer 外链，不包含 iframe。样本量不足以将差异归因于某个组件。

## W8 样式和布局（常用范围已完成）

**选型与所有权。** 沿用 W2 的 `cssparser 0.38` 和 `selectors 0.41`，引入 `csscolorparser 0.8.1` 处理颜色、`Taffy 0.11.0` 求解块、Flex 和 Grid。Taffy 只消费临时盒树，不持有浏览器 DOM。这样既能复用已有的节点身份、表单状态和选择器，又不需要为完整 Stylo 维护另一层 DOM 适配。IDL 归档、V8、Environment 和 Host SDK 版本不变。

- [声明与级联](../src/rust/web/src/tree/style/cascade.rs)：优先级、源码顺序、important、继承、自定义属性、var 回退及循环、calc、相对单位和常用盒简写。节点保留有序行内声明，直接设置属性会重新解析，逐项写入通过统一 DOM 入口反射并通知 MutationObserver。规则编辑与 style 元素文本独立；替换文本会解除旧表的关联。
- [样式与几何](../src/rust/web/src/tree/style.rs)：Document 持有按带代次 NodeId 索引的解析规则、计算样式和几何结果。DOM、表单或样式变化使该文档失效，下次读取时共同计算。子文档使用 iframe 的内容盒。`getComputedStyle()` 为实时只读视图，`getBoundingClientRect()` 和 `getClientRects()` 为快照，节点移动、收养与文档退役不复用过期结果。
- [外链](../src/rust/bindings/src/service/loading/stylesheets.rs)：复用 W7 的文档请求、票据、脚本资格和加载屏障。支持同源及跨源 HTTP(S) 样式、逐跳检查、动态加载、移除与迟到丢弃；跨源 CSS 可应用，但未授权的 `cssRules` / `rules` 读取抛 `SecurityError`。匹配的解析器样式表阻塞后续普通和 defer 脚本。
- [绑定](../src/rust/bindings/src/service/style.rs)：Rust 在链接阶段确定执行域，内部 Binding Plan 12 补齐通用动态属性读写、字符串索引和参数子类型校验。C++ 不识别 CSS 名称。两套 IDL 各有 [73 个动作](../docs/WEB-API-BRIDGE-COVERAGE.md#W8-样式和布局)从占位转为 Rust 服务。默认边框简写按 DomRules 区分 Chrome 145 与 154 的序列化。

**范围。** [实现边界](../docs/ARCHITECTURE.md#样式和布局)：常用 CSS 属性、light DOM、基本媒体类型与二维变换。文本度量近似，未覆盖完整行内排版、字体塑形、伪元素、通用 at-rule、构造样式表、完整跨源 CSSOM 授权或像素绘制。跨源 CSS 可应用，未授权的规则读取会被拒绝。Grid 只支持有界显式轨道，release 盒树按 96 层保护 owner 栈。

### W8 验收

- 复用 `build/runtime-ninja` 增量构建。Rust 工作区 17 项、原生 3 项、SDK 2 项通过。单份 wheel 在 3.15、3.15t 各通过 20 项 pytest 和安装自检；Clippy、Ruff、布局、依赖图与 PyO3 审计通过。3.15t 导入后 GIL 保持关闭。
- [同页串行对照](../tools/compare_chrome.py)：Chrome 145.0.7632.162（896 接口）和 154.0.8030.0（917 接口）× 两种解释器 × Trace off / bindings / deep，12/12 通过。检查外链阻塞、声明及描述符、表单状态、祖先变更、规则编辑与替换、隐藏与脱离、盒模型、二维变换、Flex/Grid 及 iframe 动态视口。专项 15 个节点的 17 项几何/样式观测与两版 Chrome 一致。
- [生命周期回归](../tests/python/test_runtime.py)：跨 Realm 收养后保留声明和旧矩形、非法接收参数先于后续转换报错、计算样式拒写、观察者旧值、移除在途样式表恢复脚本且无迟到事件。[V8 强制 GC](../src/tests/bindings.cpp)验证声明与节点互相保活且最终可回收。另用四个 Profile 并发运行 480、640、960、1280 像素视口，各导航 5 轮，两个解释器的 vw/vh、计算值和几何隔离均通过。

### W8 性能复测

复用[导航基准](../tools/bench_navigation.py)，同一主机交替运行 W7（`9bb15b4`）与 W8，新旧旧新、旧新新旧各一组；每种解释器和版本各 4 个独立进程。每进程 1 个 Browser、4 个 Profile、64 个 Page，预热两轮、正式五轮，每轮每页四次导航，校验扩展和引擎摘要、4,224 个请求及脚本结果。表内为进程指标均值，运行中内存为各轮末中位数再平均。

| Python | 建页 ms/页 | 页/s | CPU ms/页 | P95 ms | 运行中 MiB | 关闭后 MiB |
|---|---:|---:|---:|---:|---:|---:|
| 3.15 | 9.82 → 9.99 | 665.67 → 655.01 | 20.76 → 21.57 | 176.98 → 170.88 | 1193.92 → 1114.41 | 51.58 → 51.48 |
| 3.15t | 9.73 → 10.11 | 675.02 → 633.51 | 21.04 → 21.90 | 166.96 → 181.23 | 1381.19 → 1225.80 | 170.66 → 168.39 |

**待定位。** 该导航页面不读取布局。吞吐分别下降 1.60% 和 6.15%，每页 CPU 分别增加 3.88% 和 4.05%。3.15t 交换顺序后仍有回退，P95 上升 8.54%。应在相同负载下拆分 Context 安装、DOM 挂载与资源调度成本，不能直接归因于 Taffy。

另测 200 个子元素的布局，脚本每次同时核验 `offsetWidth` 和保留的计算样式 `width`。五轮中位数：3.15 / 3.15t 缓存命中（每轮 10,000 次）为 2.07 / 2.09 µs；每次切换祖先 class、自定义属性变化后重算（每轮 24 次）为 7.39 / 7.45 ms。当前按整个文档重算，尚无子树增量失效。以上均为本机结果，未修改基线。

## W9 已完成 · DedicatedWorker 与跨 Realm 消息

- **Rust ownership。** [Message broker](../src/rust/bindings/src/messaging.rs) 只跨 owner 搬运结构化数据、transfer endpoint 和唤醒通知。DedicatedWorker 使用独立 owner、Isolate 和 Session；父页与 Worker 的消息都排入目标 owner 的任务队列。MessageChannel / MessagePort 在 Rust 保存 endpoint 身份、排队状态、transfer、start、close 与资源回收。
- **启动与生命周期。** Worker 入口请求复用 Profile 网络与 Cookie 配置，创建者文档代次取消迟到结果；classic HTTP(S)、Blob、data URL 和 Worker 全局 postMessage 已连通。terminate、close、owner 退役清理运行线程。模块 Worker、SharedWorker、ServiceWorker 与 importScripts 尚未实现。
- **克隆与事件。** `postMessage` 与 structuredClone 共用 ArrayBuffer、typed view、原生对象和 MessagePort 的校验与传输。消息事件由 Rust EventTarget 安排，消息和 Worker error 为 trusted；Worker 的 `MessageEvent.source` 为 null，符合 145 / 154 本机 Chrome 对照。跨 owner 的 WindowProxy source 尚未覆盖。
- **失败清理。** 出队后若接收对象准备失败，会撤销未发布的对象句柄并丢弃转移 endpoint。MessagePort 两次有序投递与 endpoint discard 有回归；普通 Worker 加载失败产生 `Event` 而不是 `ErrorEvent`，这是 Chrome 实测到的行为。

### W9 验收与审查

- 通过定向 Worker / MessagePort 测试：transfer 后旧包装器保持无操作状态、消息顺序与 trusted 标志、Worker 双向 source、凭据 omit/same-origin、Worker 失败事件及 Cookie。分离跨源 CSS 样式表由 W8 审查补入回归。
- Chrome 145.0.7632.162 与 154.0.8030.0 的离线探针确认：DedicatedWorker 发给创建页面的 `MessageEvent.source` 为 null；Worker 收到 Window 消息时 `event.source` 也为 null；Worker 脚本加载失败的 error 事件不是 `ErrorEvent`；跨源 CSS 可应用且 `cssRules` 抛 SecurityError。
- W9 相对 W8 在 145 / 154 Window 计划中各有 27 个动作转入 Rust 路由（17 个 `rust_effect`、10 个 `rust_data`）。两版 `tools.idl.audit` 均通过；审计保留实例模板中的继承副本，同时按声明接口统计动作，不重复计数祖先 slot。
- 增量 C++ / Rust 构建及原生 CTest 3/3 通过；bindings 定向计划测试通过，`pyv8c-web` 10/10 通过。新 wheel 的完整 Python 测试在 3.15 和 3.15t 均通过，Chrome 145 / 154 × 3.15 / 3.15t 四组完整对照均通过。
- W8 审查确认分离节点 `getComputedStyle()` 在 Chrome 145 / 154 与当前实现均返回空字符串，原先报告的“缺计算样式”不构成缺陷。Release 盒树 96 层上限仍可能截断更深后代几何；本轮没有提高递归上限。W8 样式和布局热点需用独立 CSS 基准测量，导航基准不读取几何，不能作为布局性能结论。基址 URL 增加文档级版本缓存，仅在 `<base href>` 或包含 base 的结构变更时失效，避免资源解析对静态 DOM 重复扫描。

## W10 已完成 · 常用存储、Canvas、SVG 与媒体查询

本批将媒体范围定为查询环境和视口条件。音视频播放、设备采集、完整绘图及全部 SVG 几何不在本批范围内。分项限制见[覆盖清单](../docs/WEB-API-BRIDGE-COVERAGE.md#w10-存储canvassvg-与媒体查询)。

| 能力 | 状态归属与行为 | 验收重点 |
| --- | --- | --- |
| [Web Storage](../src/rust/web/src/storage.rs) | Rust 按来源管理内存存储区。Profile 共享 localStorage，顶层页面共享 sessionStorage，包装器归各自 Realm | 多页并发、跨 Profile 与来源隔离、导航返回、配额失败、转换重入、移除 iframe 后旧对象失效 |
| [Canvas 2D](../src/rust/web/src/tree/canvas.rs) | 位图随节点释放，宽高写入重置绘图状态，复用 2D 上下文和 CSS 颜色解析 | 纯色矩形、裁剪、透明度、清除、重置、零尺寸、PNG 解码像素 |
| [SVG](../src/rust/web/src/tree/svg.rs) | 几何对象由 Rust 持有，矩阵乘法与 CSS 共享，getBBox 返回独立快照 | 点和矩阵变换、求逆、异常顺序、基础图形与分组、修改属性后重读 |
| [媒体查询](../src/rust/web/src/tree/style/media.rs) | matchMedia、样式表 media 和解析期阻塞共用条件判断。设备值来自 Profile，视口来自文档 | 尺寸、方向、分辨率、组合条件、iframe 宽度变化后读取已有列表 |

### W10 架构与验收

- 普通调用走 Rust 的 Service 和 Data 计划。V8 通用适配器按计划处理数值、字典和动态属性，跨窗口借用时核验全局对象和来源令牌。Engine 内部版本为 `0x4e52000b`，绑定计划 14，公开 Host SDK 保持 16。Profile 句柄由引擎 DLL 内部的 Rust 创建和释放。
- 修复 SDK 配置加载时继承属性重复登记的问题。实例模板继续安装继承成员，覆盖目录按声明接口输出。两套 IDL 审计各新增 67 个原生动作，其中 59 个 Data 和 8 个 Service。普通占位分别剩 7772 和 8102 个。
- 使用 `build/runtime-ninja` 增量构建。Rust 22 项、Realm 和绑定 3 组、SDK 2 组通过。3.15 与 3.15t 在独立环境各通过 23 项 Python 测试。PyO3 审计确认同一 wheel、同一扩展、对应的引擎与资源，GIL 模式保持不变。Clippy、格式及布局检查通过。
- [串行本机对照](../tools/compare_chrome.py)覆盖 Chrome 145.0.7632.162 和 154.0.8030.0，分别比对 896 和 917 个接口及页面行为。每版分别对照 3.15 和 3.15t 的关闭 Trace、bindings、deep 模式，共 12 组通过。存储键按集合比较，保留了两版对原型同名键的不同删除结果。PNG 比较解码像素，编码字节可能不同。

## 各阶段通用：未实现成员的默认行为（已完成）

优先实现常用能力。其余已暴露的成员走[原生占位](../docs/IDL.md#未实现成员)：普通方法和 getter 返回 undefined，setter 空操作，Promise 兑现为 undefined，合法构造器保留空实例。Rust 复用每页诊断计数，首个命中提醒；Trace 仍保留未实现分类。真实异常、非法调用和显式覆盖独立处理。Host SDK 16、两版 IDL 归档和覆盖统计口径不变。

## 验收约定

- 增量复用 `build/runtime-ninja`。改领域行为先测对应 Rust crate 和 V8 集成。跨语言或发布边界变动执行完整构建、单 wheel 双解释器验证和布局审计。
- 用相同本地页面和脚本串行对照匹配的 Chrome 145、154。分别验证结果、异常、身份及适用的导航、GC、关闭场景。Trace 默认关闭，普通和深度模式另查观测是否改变行为。
- 以 `tools.idl.audit` 记录真实路由。接口出现、原型反射通过或 Python 覆盖不能计为原生行为已实现。占位仅在有实际行为时移除。
- 沿用整页和热点基准。优先解决可复现的明显回退、长期资源增长和算法复杂度问题。单独保留原始基线。

开发入口见[架构](../docs/ARCHITECTURE.md)、[开发规范](../docs/DEVELOPMENT.md)、[ABI](../docs/ABI.md)、[覆盖口径](../docs/WEB-API-BRIDGE-COVERAGE.md)和 [Trace](../docs/TRACE.md)。
