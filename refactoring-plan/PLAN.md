# 运行时架构收敛

基线：`d13789d`。遵守 [架构边界](../AGENTS.md) 和 [开发规范](../docs/DEVELOPMENT.md)。保留 Python 外观、Rust owner 和操作票据、不可变 IDL 计划、V8 适配层、独立日志进程。以减少实际重复、明确所有权和减少新增 API 的修改点为准，不引入动态注册、通用生命周期框架或新的线程模型。

| 批次 | 改动和验收 | 状态 |
|---|---|---|
| A1 关闭 | Python 明确区分 OPEN/CLOSING/CLOSED，跨层释放在锁外进行；失败保留子对象以便重试，并发 close 串行化。SDK 原操作票据和 join 机制保持不变。 | 完成 |
| A2 执行 | 提取 owner/execution.rs 与 owner/navigation.rs，共用带 unwind 恢复的操作进入/退出；OperationId 作为内部新类型，公开整数边界不变。 | 完成 |
| A3 登记 | plan/registration.rs 同时生成 V8 Slot 与 Rust Call，Call 集中保存 action、目标和静态接收者信息，领域的参数转换及执行路径仍各自保留。 | 完成 |
| A4 类型 | 移除按 slot 平行对齐的 action/functions/domains/static_slots 集合，增加构建不变量；仅将操作票据在 Rust 内部类型化。ABI 布局和 Binding Plan 版本未变。 | 完成 |
| A5 文档 | Phase::Parsing 持有 parser，增加 Completing 状态；具名转换集中维护 parser、通知和取消的不变量，Load/Finish 再检查当前阶段。 | 完成 |
| A6 诊断 | 新 diagnostics Reporter 给 ABI 输入、过期身份、返回契约和 unwind 分类；receiver 的 Web IDL TypeError 仍走原路径，ABI 结果和异常模型不变。 | 完成 |
| A7 V8 资源 | State::ClearRealmHandles 与 ReleaseWrapper 收拢 Context 回调根和弱包装器释放；Realm 退役先由 Rust 决策、观察者释放后再清 V8 handle。无新增 ABI。 | 完成 |
| A8 日志 | ipc/protocol.rs、publisher.rs、writer.rs 按职责拆分，共享序号和普通追加文件语义不变；同步删除实施记录中遗留的索引、校验和恢复说明。 | 完成 |

## 验收方式

按风险补充核心回归，用 `build/runtime-ninja` 做定向增量及完整 SDK 构建。对同一 wheel 运行 Python 3.15、3.15t 全量与打包审计，串行对照 Chrome 145/154 的原型及本地页面行为。保留原有测试时限与断言，单独记录差异。


## A1–A8 实施与验收结果

- **关闭与 owner**：Python 子对象关闭前释放 Browser/Profile 状态锁，失败对象继续保留以便重试。回归覆盖 child close 首次失败、再次关闭成功、同时发起 close，以及 Trace 建页与 Browser 关闭的锁序竞态。Owner 统一设置活动操作票据、捕获执行退出、撤销票据并重置 V8 termination；导航提交使用同一执行入口。
- **绑定计划**：Rust 每个实际槽位创建一个 Call，调用方从 Call 读取 action、native capability、领域 target 与 static 接收者属性。原始 Slot 和 C++/Rust ABI 的尺寸、版本、安装顺序均未调整。
- **文档阶段**：parser 被收进 Parsing 状态，Completion 只可从 Completing 正常结束；取消清理待执行资源并清除成功通知。已有导航、脚本顺序、子页面和关闭回归均通过。
- **错误与句柄**：Reporter 仅对进入 ABI 的错误结果记录内部类别，普通 receiver 错误依旧由 Web IDL 转换返回 JS 异常。Context 和包装器仅由 owner 所在 Isolate 线程访问，释放顺序沿用现有 V8 GC 和 Realm 退役机制。
- **日志**：拆为共享结构/OS handle、发布/背压、sidecar 消费三部分，日志编码、发布顺序、普通文件格式及故障范围保持不变。移除重构计划中的旧索引、CRC 和日志恢复描述。

使用 build/runtime-ninja 完成完整 SDK/wheel 验收：Rust workspace 35 个测试通过，C++ realm 与 Chrome 145/154 bindings 3 组通过，SDK Chrome 145/154 2 组通过。Python 3.15 与 3.15t 使用同一 wheel，各 37 项全部通过；PyO3、wheel 内容和 210 个 Rust 文件布局检查通过。Chrome 145（896 个接口）和 154（917 个接口）对照均覆盖 basic/deep 两种本地 fixture 与两种 Python ABI，全部匹配。未进行页面吞吐基准，因本轮重构目标是结构和生命周期，不据此宣称性能提升。

关键产物：build/runtime-ninja/architecture-final.log、build/runtime-ninja/python-verification.json、build/architecture/ Chrome 对照结果。最终 wheel SHA-256 为 61847ea5aae7a37065749eeea3aff6e3e049da94b6781ea053b2b01e4b24ddfa。当前分支保留为未提交工作区修改。

## TLS 配置扩展（已完成）

保持 wreq 修订 `db2e54e` 和 Transport 架构，沿用 `tls_profiles.json` 的 `schema_version: 1`。新增 15 个字段，覆盖 ALPN/ALPS、会话票据与恢复、ECH GREASE、OCSP/SCT、记录大小、重协商、委托凭据、信任锚 ID 和服务端填充。Rust 统一处理目录、显式覆盖、协议约束和后端映射；Python 提供类型和配置入口。两份内置预设显式列出原有 ALPN 顺序。详见 [TLS 配置与验证边界](../docs/NETWORK-TLS-PRESETS.md)。

- 增量复用 `build/runtime-ninja`：Rust 37、原生 3、SDK 2 项通过；3.15 和 3.15t 各 37 项通过，同一 wheel 和扩展通过 PyO3 审计。两种解释器分别执行文档 3 个示例通过。
- 两种模式均通过本地 HTTPS 回环测试。自定义目录与 Profile 覆盖的 ClientHello 可区分 ALPS 新旧编码、5 种 ECH GREASE 配置的扩展声明、空列表和扩展省略。真实握手覆盖 TLS 1.2/1.3、HTTP/1.1 和 HTTP/2、同 Profile 重连恢复及跨 Profile 隔离；不受信证书和主机名不符仍拒绝。没有将客户端声明当作服务端已协商的能力。
- [双版本 Chrome 实测](../docs/NETWORK-TLS-PRESETS.md#本机-chrome-对照)：两个内置预设启用 ALPS、OCSP、SCT、ECH GREASE 和会话缓存，154 增加与当前默认根库匹配的 11 个信任锚 ID。默认首次握手的扩展编号集合已对齐；预设仍只发送 JSON 中声明的套件列表，154 信任锚集合与顺序仍有差异。3.15 和 3.15t 分别 20/20 次回环重连恢复成功。
- 证据：`build/tls-compare/` 下的 `before*.json`、`after*.json`、`free*.json`、`anchors.json` 和 `summary.json`；`build/runtime-ninja/` 下的 `tls-chrome.log`、`python-verification.json`、`transport-315.json`、`transport-315t.json`。wheel SHA-256：`c65775266a3385d462f9eda11b1efdb529f8f4ece1c286255c0306eb733a2998`。

## C1–C6 套件与信任锚配置（已完成）

沿用 Transport、目录格式 1、wreq `db2e54e` 和 btls `bfa0872`。core 直接读取已锁定的 btls 元数据；无新包、版本升级或 C++/ABI 改动。使用见[配置示例](../docs/NETWORK-TLS-PRESETS.md)。

| 项目 | 交付与验证 |
| --- | --- |
| C1 能力与策略 | 临时 SSL 上下文只读取一次 BoringSSL 的套件元数据；TLS 1.2 直接暴露后端清单，TLS 1.3 走 wreq 类型映射。当前构建 TLS 1.2 清单 29 项、TLS 1.3 清单 3 项。pyv8c 只负责名称规范化、重复项和协议组合校验。 |
| C2 数据归属 | 版本选择、顺序与 ID 均在 `tls_profiles.json`。TLS 1.2 支持 IANA 和 BoringSSL 两种名称，按同一套件去重，保留用户指定顺序。 |
| C3 信任锚 | 预设 `trust_anchors_scope` 默认 `independent`；内置 154 显式选择 `profile_roots`。用临时证书验证更换根库时的保留与省略，不受信证书仍被拒绝。 |
| C4 能力查询 | `cipher_suites` 直接报告当前可配置的 TLS 1.2/1.3 清单，`tls12_iana_names` 提供 TLS 1.2 别名映射。错误包含预设名及字段路径，区分未知名称与重复项。 |
| C5 覆盖与隔离 | Browser 与 Profile 共享不可变目录，按最终预设、Browser 显式项、Profile 显式项合并。覆盖失败不污染已有配置；空列表和 null 含义单独验证。 |
| C6 实测 | 两种 ABI 均验证外部目录的 ClientHello 顺序、TLS 1.2/1.3 实际协商、证书与主机名拒绝、HTTP/2、代理与连接隔离。Chrome 145/154 分别对照域名和 IP 各 5 轮，pyv8c 共 40/40 次重连恢复。内置 145 仅套件不同，154 另有信任锚集合差异。 |

增量复用 `build/runtime-ninja`：Rust 37 项、原生 3 组、SDK 2 组、Python 3.15 和 3.15t 各 37 项通过。双版本 Chrome 页面行为 16 组匹配。两个 ABI 各执行 3 个文档示例及全部 6 个 IANA 名称。Clippy、Ruff、布局和 PyO3 审计通过，wheel SHA-256 `c58724cd1451e3ef266e998d596f0c9f62c4872398d0ae9f6aebdb23fe9ebf24`。

证据在 `build/tls-c1-c6/`。3.15 首次额外回环 `/drip` 等待响应头超时一次，原 200 ms 读取预算下随后两轮通过，未确认单次超时根因。首次 Chrome 145 共用端口时收到 16 份而非 15 份 ClientHello；改用同证书、独立端口，保留严格数量断言，并逐条核对成功握手与服务端采样。原始失败与复测日志分别保留。

### C4 补充：后端套件范围与顺序验证（已完成）

Rust 直接从锁定的 BoringSSL 清单生成 `cipher_suites`，不再生成限制诊断，也不按 AEAD、密钥交换或认证类型筛除 TLS 1.2 套件。名称仍按 BoringSSL 名称规范化，并验证未知名称、重复项和列表下标。

复用 `build/runtime-ninja` 增量构建。Rust、原生、SDK、Python 3.15 / 3.15t、Clippy、Ruff 和 PyO3 审计通过。新增 `verify_cipher_suites.py` 逐项测试 29 个 TLS 1.2 和 3 个 TLS 1.3 套件：27 个完成本地真实握手，5 个 PSK 套件因当前 wreq 没有 PSK 客户端回调而在 ClientHello 前由 BoringSSL 停用；没有套件被 pyv8c 配置校验拒绝。Browser 顺序、Profile 反向覆盖、Browser 显式覆盖和 Profile 覆盖均通过。证据：`build/cipher-suites-315.json`、`build/cipher-suites-315t.json` 和 `build/runtime-ninja/python-verification.json`。

### Chrome 154 预设修正

将 Chrome 154 抓取到的 12 项 TLS 1.2 套件和 28 个 Trust Anchor ID 写入 `chrome154` 预设。使用 `compare_profiles.py` 对 Chrome 154 与同一临时 CA 的回环连接进行比较，归一化 GREASE 和随机扩展顺序后，`localhost`、`127.0.0.1` 两种主机名的 ClientHello 字段差异均为空；两种地址下 Chrome 与 pyv8c 各 5 轮会话恢复均通过。证据：`build/tls-compare/chrome154-fixed.json`。完整 Python 3.15 / 3.15t 各 37 项、Rust workspace、SDK 和逐项套件回环均通过。

### Chrome 145 预设修正

将 Chrome 145 实测的 6 项 CBC / 静态 RSA 套件加入 `chrome145` 预设，使其 TLS 1.2 列表与 Chrome 145 的 12 项 ClientHello 套件一致。两种主机名的归一化字段差异均为空，Chrome 与 pyv8c 各 5 轮会话恢复均通过。证据：`build/tls-compare/chrome145-after.json`。重新构建 wheel 后，Python 3.15 / 3.15t 各 37 项、Rust workspace、SDK 和 TLS 套件回环验证通过。

## evaluate 性能 P0–P3

依据 build/bench-eval-path/REPORT.md 的分段诊断。本批不调整执行语义、V8/网络依赖或原生 ABI；C++ 改动仅用于 V8 字符串编码与已编译 Script 句柄的缓存，缓存属于 Realm，由 owner 访问，随 Realm 释放，不能跨 Context 共用。

| 项目 | 实施与验收 | 状态 |
|---|---|---|
| P0 | Rust 接收端受检 UTF-8；V8 直接编码为 C++ 结果缓冲；校验 ASCII/中文/emoji/NUL/孤立代理及大字符串 | 完成 |
| P1 | Realm 专属、有条数和源码字节上限的 LRU UnboundScript 缓存；验证副作用、重声明、异常文件名、跨 Realm、导航与关闭 | 完成 |
| P2 | 同步操作单消费者移动交付，保留异步 Slot 的多等待者与通知；使用原 owner 队列、票据、deadline、取消和关闭路径 | 完成 |
| P3 | 扩大整数/浮点/数组/JSON/正则负载，串行 Chrome 145/154 对照；单列数学内核版本差异，不替换内建或改变 V8 版本 | 完成 |

复用 build/runtime-ninja 增量构建，双 Python ABI 全量及原生回归。性能使用同一机器、独立子进程、前后交替，每进程预热后五轮，保留均值/P95/P99、CPU、内存及所有原始轮次。优化前安装包冻结于 build/eval-p0-p3/before-site。

### P0–P3 验收结果

已完成，详见 [性能与验证报告](EVALUATE-PERFORMANCE.md)。Rust 37 项、原生 3 组、SDK 2 组、两种 Python 各 38 项通过；同一 wheel 和扩展通过 PyO3 审计。Chrome145/154、本地 basic/deep 场景及两 ABI 的 16 组主机对照通过。关闭/取消回归至少五轮，编码、文件名、声明、副作用、导航与 Realm 隔离均验证。

在同机前后交替的正式 wheel 测试中，64 KiB ASCII 返回延迟降低 36%（3.15）/45%（3.15t），1 MiB 降低 39%/51%。短调用整体无稳定大幅改善，3.15 的 navigator P99 存在回退；并发 JSON 吞吐未提升。单独比较缓存时，重复 32 KiB 源码约降低 20%，一次性源码有约 1 µs 开销。直接复用 bound Script 的早期方案在 let 重声明回归失败，正式实现使用每次重新绑定的 UnboundScript，未保留该不安全路径，也未宣称原型 IIFE 的数倍收益。

P3 验证了整数、数组、JSON、正则与数学负载，保留当前 V8 行为。大输入、NaN、Infinity 和有符号零与 Chrome154 对照一致；三角函数仍主要受当前引擎内核影响。没有更换数学内建、删除检查点或增加忙等。原始数据、优化前包、隔离单项实验及验证日志在 build/eval-p0-p3；本轮未提交 Git。
