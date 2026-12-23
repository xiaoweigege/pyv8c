# 运行日志实施记录

同步和异步用法、输出模式、控制台颜色、背压与持久化保证见[运行日志与控制台输出](../docs/LOGGING.md)。

## L9–L14 同步发布与事件循环

| 阶段 | 验收目标 | 状态 |
|---|---|---|
| L9 | 对照原版线程池路径，测量发布、并发与事件循环延迟 | 完成 |
| L10 | Rust 提供立即发布与限时等待两条入口，返回前完成共享内存交接 | 完成 |
| L11 | 预分配共享空间，按实际载荷增长，拥塞明确可重试 | 完成 |
| L12 | 同步和异步共用 Loguru 风格方法及发布回执 | 完成 |
| L13 | 验证宿主强杀、writer 停顿、并发、关闭和控制台阻塞 | 完成 |
| L14 | 对比旧版与 Loguru，双 ABI 全量验证及用法说明 | 完成 |

## 当前实现

- Python 的 [LogConfig 和 Logs](../src/pyv8c/logging.py) 负责配置、调用点和输入校验。异步入口在 [async_api.py](../src/pyv8c/async_api.py)，按级别写入直接返回回执，异步 `write`、`flush`、`stats` 需 `await`。`bind` 同步返回带字段的日志对象。用法见[日志文档](../docs/LOGGING.md)。启用日志时每个 Browser 启动一个 Rust 写进程。
- Host 将运行事件交给 Browser 级 [LogContext](../src/rust/logging/src/logging/mod.rs)。Host 线程使用 tracing，Engine 的首次未实现告警经过 Host 提供的日志回调。事件不逐条进入 Python。
- [IPC](../src/rust/logging/src/logging/ipc.rs) 使用 16 MiB 预分配字节环，单条上限 64 KiB。记录使用对齐的长度头和连续载荷，尾部不足时从环首写入载荷。生产者填完完整记录再发布。写进程等待唤醒事件和宿主进程句柄，宿主单独异常退出后继续排空。文件输出先写正文，再写必要的索引，显式 flush 和关闭时同步。重新打开时验证并恢复有效前缀。
- [控制台线程](../src/rust/logging/src/logging/console.rs) 使用与文件共用的 [Loguru 格式化器](../src/rust/logging/src/logging/journal/format.rs)。仅控制台逐批等待 stderr 写入确认。双输出最多保留 512 条待显示记录，控制台线程合并已经到达的小批次，文件写入路径不等待终端。关闭时先同步文件，再有限等待控制台。仅文件时不启动该线程。

## L9–L14 验收

`build/runtime-ninja` 增量构建生成的 wheel SHA-256 为 `1f7ee67182c404b50db7e18707959af150e02e7d7e918c929f85bb0c87e72bdf`。Rust 35 项、C++ 3 组、SDK 2 组、3.15 和 3.15t 各 31 项通过。两种解释器加载同一扩展，PyO3、SDK、依赖及源码审计通过。两个文档示例均在临时目录验证，覆盖相对路径、切换工作目录、自动创建子目录和索引。

- 写进程暂停后，宿主连续收到 8,192 份发布回执。强制结束宿主再恢复写进程，两个 Python 版本分别验证 Loguru 文本和 JSONL，四组共 32,768 条，均按序恢复并通过 CRC 和索引校验。
- 写进程暂停时，每组接受 509 条约 32 KiB 的记录后报告背压。限时写入按预期超时。另一个等待者占用发布入口时，事件循环连续 500 次尝试均立即收到未发布错误，并可逐次让出执行权。恢复后等待者取得下一序号，四组各 1,200 条大记录跨环回绕校验通过。
- 8 线程共 16,384 条，3.15 和 3.15t 分别有 0 和 1,956 次首次发布遭拒。仅对 `LogBackpressureError` 使用等待入口重试，最终文件逐条校验无丢失或重复。独立终止写进程后，发布及关闭均报告失败。另做 4 线程写入与重复关闭竞态，每种解释器 5 轮，所有成功回执均与文件及同步进度一致。
- 日志发布、写进程停顿、退出、并发关闭和性能的本机记录保存在 `build/l9-l14/` 下的 `stress-final.log`、`close-315.log`、`close-315t.log`、`runs.json`、`summary.json`。正式用例见[日志测试](../tests/python/test_logging.py)。

### 单协程连续写入文件

每组新进程预热 512 条，再连续写入 32,768 条中文格式化消息。三种方案同机正反交替四轮，取各指标中位数。原版使用 `await logs.info(...)`，新版直接调用 `logs.info(...)`，Loguru 使用 `enqueue=False` 的文件输出。每 32 条主动让出一次执行权。发布吞吐计到最后一条调用返回，含同步吞吐计到一次最终 `flush()` 或 Loguru 移除文件输出后执行 `fsync`。所有文件逐行核对内容和顺序。

| Python | 方案 | 发布条数/s | 含同步条数/s | 调用 P95 μs | 调用 P99 μs | 事件循环迟到 P99 μs | CPU μs/条 | 私有内存 MiB |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| 3.15 | 原异步线程池 | 13,269 | 11,714 | 93.00 | 144.35 | 81.30 | 103.24 | 40.39 |
| 3.15 | 立即发布 | 268,185 | 56,148 | 4.10 | 6.15 | 328.10 | 7.39 | 39.93 |
| 3.15 | Loguru 0.7.3 | 54,609 | 39,573 | 21.60 | 29.05 | 1128.70 | 18.60 | 20.68 |
| 3.15t | 原异步线程池 | 15,644 | 13,572 | 75.25 | 127.05 | 65.65 | 90.84 | 116.41 |
| 3.15t | 立即发布 | 241,256 | 82,320 | 4.60 | 6.35 | 275.05 | 8.34 | 114.84 |
| 3.15t | Loguru 0.7.3 | 48,005 | 35,961 | 24.65 | 33.95 | 1475.40 | 20.98 | 64.20 |

CPU 统计包含最后一次同步，内存取同步完成且 Browser 尚未关闭时的进程私有内存。pyv8c 统计宿主与写进程之和，包含浏览器运行时，未计入共享映射。Loguru 只加载日志库。含同步吞吐受文件系统波动影响，不能从此表推断完整页面吞吐。

使用 1 ms Windows 定时精度和间隔为 1 ms 的 asyncio 回调测量调度迟到。立即发布不等待磁盘、写进程或可用空间，但每条仍在调用线程完成格式化和复制。原版逐条挂起，计时回调有更多执行机会。新版每 32 条让出一次时迟到 P99 高于原版，低于本次同步 Loguru 文件输出。对调度敏感的大循环应缩小批量。

## 控制台输出验收（L9 之前）

增量构建沿用 `build/runtime-ninja`。wheel SHA-256 为 `190ee1a0980bea7415e22766034f6398f4948d411c82fc6c46da82fd281a69c4`。Rust 35 项、原生 3 项、SDK 2 项、Python 3.15 和 3.15t 各 30 项通过，wheel 与 PyO3 审计通过。

- 在 Windows 控制台读取字符与颜色属性，确认时间、来源、错误级别和消息着色。重定向、彩色文本与无色 JSONL 见[日志回归](../tests/python/test_logging.py)。
- 终端管道保持打开但无人读取时，1,024 条文件记录仍按序同步。断管时文件同步 100 条，控制台未确认 100 条。仅控制台断管报告写入错误。双输出宿主强退检查见 [wheel 验收](../src/tests/wheel.py)。
- 暂停写进程，填满 256 槽后验证超时，再恢复并核对等待者、8 个线程并发写入和空闲唤醒，两种解释器各有 33,153 条按序发布、写出并同步。

单生产者，每轮 32,768 条带字段的日志，同机正反交替四轮取中位数。双输出由管道持续读取带颜色的 stderr，四轮均无跳过。文件逐条核对顺序和内容。发布计时到最后一次 write 返回，含同步计时到显式 flush 返回，不含启动和关闭。

| Python | 模式 | 发布条数/s | 发布 P95 μs | 含同步条数/s |
|---|---|---:|---:|---:|
| 3.15 | L8 仅文件 | 132,793 | 8.25 | 70,318 |
| 3.15 | 仅文件 | 147,789 | 7.45 | 63,712 |
| 3.15 | 双输出 | 143,681 | 7.55 | 74,518 |
| 3.15t | L8 仅文件 | 115,239 | 9.95 | 71,373 |
| 3.15t | 仅文件 | 137,779 | 8.00 | 73,699 |
| 3.15t | 双输出 | 134,520 | 8.15 | 64,819 |

同版本双输出相对仅文件的发布吞吐分别低 2.8% 和 2.4%。同步耗时受文件系统影响，方向在两种解释器上不同。3.15t 双输出含同步吞吐低约 12%，不能承诺所有负载下零开销。该对照不包含真实终端渲染耗时。原始数据在 `build/runtime-ninja/console-perf-True.json`（3.15）和 `console-perf-False.json`（3.15t）。

## L1–L8 实施进度

L1/L2 曾通过独立日志实验验证：Loguru 默认格式与 0.7.3 逐字节匹配，恢复用例 28/28， publication 模式宿主强杀用例 6/6；满环 256 条也已全量恢复。D 盘、64 个 producer 四轮下，Rust publication 模式端到端中位数约 171k/180k 条每秒（Loguru/JSONL），P95 约 0.42/0.53 ms；同盘 Python 3.15 Loguru 默认同步 sink 约 24.5k 条每秒。此结果来自独立 probe，不能当成已完成生产接入的页面性能。

| 批次 | 交付 | 放行条件 | 状态 |
|---|---|---|---|
| L1 记录契约 | Loguru 默认文本、可选 JSONL、事件序号、CRC、索引及恢复 | 字节/CRC/索引校验、格式冲突、尾部隔离、中段损坏拒绝、重启追加 | 独立验证完成 |
| L2 交接验证 | Windows 共享内存 ring、独立 writer、host process handle、publication-ack 模式 | Host-only forced exit、missed wakeup、满环、writer drain 与 final sync | 独立验证完成 |
| L3 Rust writer | 将生产协议接入 Host-client；Browser 级 Arc LogContext；构建并打包 sidecar executable | 协议握手、单 writer 锁、配置隔离；未配置零进程；sidecar 缺失显式失败 | 已完成 |
| L4 Python API | LogConfig、Logs、LogReceipt、LogStats、LogError；Browser sync/async API、类型声明和 wheel 资源 | write 在 publish 后返回；flush 是显式同步屏障；3.15/3.15t API 与取消通过 | 已完成 |
| L5 运行事件 | tracing Layer、Rust host/web 事件、未实现成员首次警告、脚本/后台/导航/请求异常 | 每个 Browser 路由隔离；不逐条进 Python；不开启时无 IPC/格式化；Trace 语义不变 | 已完成 |
| L6 背压诊断 | 有界发布协议、控制通路、stats 和 writer 故障状态 | 满环不丢已发布事件、不写过界；writer death 立即可见；Page owner 不做磁盘 I/O | 已完成 |
| L7 收尾恢复 | Browser / Profile / Page / interpreter 关闭及 crash recover | Host-only kill 多轮；关闭无子进程/handle/mapping；异步 close 取消与迟到日志正确 | 已完成 |
| L8 整体验收 | 双 Python ABI、wheel、全量、页面 fixture、性能和故障矩阵 | 3.15/3.15t full tests、同机交替 benchmark；报告发布延迟、完整性、CPU、内存、关闭时长 | 已完成 |

## 文件模式初版验收记录

L8 验收 wheel 为 `build/runtime-ninja/wheels/pyv8c-0.1.0-cp315-abi3.abi3t-win_amd64.whl`（SHA-256 `4d0927d42c636908086eefa3918029b1c6524e39e390cb6c9226eff3fb2c4a0c`）。当时的 Python 验收记录显示标准 Python 3.15 与 free-threaded 3.15t 各 28 个测试通过；同一 wheel、同一 `_pyv8c.pyd` 和 `pyv8c-log-writer.exe` 已完成 PyO3、SDK、布局和依赖审计。完整构建还通过 Rust workspace/Clippy、3 组 C++ 测试和 2 组 SDK 测试。

最终 wheel 的双 ABI 日志矩阵结果保存在 `build/log-l8/final-315.json` 与 `build/log-l8/final-315t.json`。两种格式的单条和 256 条宿主强杀场景均按序恢复、CRC/索引校验通过，报告 `complete=true`。最终四轮压力结果同样保存在这两个文件：发布、端到端排空、P95、CPU、内存、关闭时长和 backpressure 均被记录。Loguru 发布模式的四轮汇总中，3.15 在 1/16/64 生产线程下约为 133.8k/54.6k/55.7k 条每秒，P95 为 8.6 μs/403 μs/2.13 ms；3.15t 约为 122.5k/247.8k/228.1k 条每秒，P95 为 9.1 μs/145 μs/741 μs。writer 峰值私有内存约 1 MiB；宿主峰值约 76 MiB（3.15）和 124/183/331 MiB（3.15t）。这些是当前机器上发布压力探针的四轮数据，不代表完整页面吞吐。Chrome 对照保存在 `build/log-l8/chrome-final/154.0.8030.0/` 和 `build/log-l8/chrome-final/145.0.7632.162/`；同 wheel 上分别 917 和 896 个接口的本地页面、事件、微任务、定时器、资源、布局、存储、Canvas、SVG 等 fixture 结果一致。

本轮未把强杀场景扩展为 writer 与 Host 同时被杀，也未声称系统掉电时不丢数据；这两类故障仍在协议保证范围之外。

实现依据是 [架构红线](../AGENTS.md) 和 [开发规范](../docs/DEVELOPMENT.md)。日志未配置时不创建文件或 sidecar；启用时未匹配 writer 协议、无法启动 sidecar 或不能得到 release publication 都必须明确失败，不能静默切换到其他保证级别。

