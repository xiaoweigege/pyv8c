# 日志实现与验收

使用方法和保证范围见[运行日志与控制台输出](../docs/LOGGING.md)。L1–L14、控制台输出和 Trace 日志接入已完成。当前实现使用普通追加文件，原有索引、校验和、损坏恢复协议已移除。

## 当前职责

- [Python 配置与调用](../src/pyv8c/logging.py)负责 LogConfig、Loguru 风格方法、调用点和输入校验。同步和异步均可直接调用 info 等方法，成功返回发布回执；异步等待空间、flush 和 stats 仍需 await。
- [Rust LogContext](../src/rust/logging/src/logging/mod.rs)接收宿主 tracing 及引擎日志，事件不逐条经过 Python。每个启用日志的 Browser 拥有独立 writer，未配置时不启动进程。
- [共享协议](../src/rust/logging/src/logging/ipc/protocol.rs)定义 16 MiB 字节环、64 KiB 单条上限、Windows 句柄与映射的 RAII，以及发布、消费和同步序号。
- [发布端](../src/rust/logging/src/logging/ipc/publisher.rs)管理发布许可、背压、writer 握手、状态、flush 和关闭等待。生产者填完完整记录后以 release 顺序发布，普通发布不等待磁盘。
- [独立 writer](../src/rust/logging/src/logging/ipc/writer.rs)等待事件和宿主进程句柄，批量追加正文，显式 flush 或关闭时同步文件。宿主异常退出后继续排空已发布记录。
- [控制台](../src/rust/logging/src/logging/console.rs)使用共用 Loguru 格式化器。仅控制台等待 stderr 确认；双输出的控制台缓冲有界，文件写入不等待终端。控制台丢弃单独计数，不影响文件已发布记录。

## 保证范围

成功的发布回执表示记录已完整交接给共享内存。Python 宿主单独异常退出后，仍存活的 writer 会将其写出。满环、写进程失效、启动失败和超时必须明确报告，未发布记录由调用者决定是否重试。Page owner 不执行磁盘 I/O。

文件支持相对路径和自动创建父目录，使用 UTF-8 Loguru 文本或可选 JSONL，不创建配套索引，不扫描或修复历史正文。flush 是显式文件同步屏障。此设计不承诺宿主与 writer 同时被强杀、操作系统崩溃或掉电时保留尚未同步的记录。

## 维护与验收

复用 build/runtime-ninja 增量构建及同一 wheel 的 3.15、3.15t 测试。核心验收保留格式、相对路径、并发发布、满环背压、writer 故障、取消等待、Trace 输出和宿主强杀后的排空行为。仅调整文件布局时共享协议版本及持久化语义保持不变。

本轮模块整理结果随[架构收敛计划](PLAN.md)记录。历史实验数据留在对应 build 目录，不作为当前产物的验收结果。
