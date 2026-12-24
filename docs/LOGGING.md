# 运行日志与控制台输出

在 `Browser` 构造时传入 `log=LogConfig(...)`。同一个 Browser 下的 Profile、Page 和 Worker 共用一个 Rust 写进程。省略 `log` 时不启动写进程，部分原有诊断仍可能出现在标准错误流。

| 场景 | 配置 |
|---|---|
| 仅控制台 | `LogConfig(console=True)` |
| 仅文件 | `LogConfig(output=path)` |
| 控制台和文件 | `LogConfig(output=path, console=True)` |
| 彩色控制台和 JSONL 文件 | `LogConfig(output=path, format="jsonl", console=True)` |

`output` 支持绝对路径和相对路径。相对路径会在创建配置时按当前工作目录解析并固定，之后切换工作目录不会改变日志位置。`console` 默认为 `False`，构造 `LogConfig` 时至少选一个目标。文件默认为 Loguru 风格的 UTF-8 纯文本；不会创建配套索引文件。JSONL 文件每行是一条独立 JSON 日志记录。`format` 只控制文件，文件名后缀不会切换格式。为不同 Browser 使用不同文件；同一 Browser 的应用日志和 Trace 共用此输出配置。

JSONL 的 `name`、`message`、`level`、`module`、`function`、`line`、`ts_us` 和 `fields` 直接位于记录顶层。`run`、`producer`、`local` 表示发布来源和当前运行内的顺序，用于关联记录。重新打开日志时直接追加，不读取原文件，也不重建跨运行序号。

## 同步调用

```python
from pyv8c import Browser, LogConfig

with Browser(log=LogConfig(console=True, output="pyv8c.log", level="DEBUG")) as browser:
    page = browser.new_page()
    language = page.evaluate("navigator.language")
    logs = browser.logs
    logs.info("浏览器语言为 {}", language)

print("未确认显示的控制台记录数", logs.stats().console_dropped)
```

`LogConfig.level` 默认为 `INFO`，只过滤框架自动记录的事件。应用显式写入的日志始终尝试发布。单条记录连同元数据上限为 64 KiB。此功能与 [Web API 运行跟踪](TRACE.md) 分开，不会自动接管 Python logging、Loguru 或 JavaScript 的 `console.log()`。

## 异步调用

```python
import asyncio
from pyv8c import LogBackpressureError, LogConfig
from pyv8c.async_api import Browser

async def main():
    async with Browser(log=LogConfig(output="logs/run.jsonl", format="jsonl", console=True)) as browser:
        logs = browser.logs
        try:
            logs.info("app.started", message="开始加载首页")
        except LogBackpressureError:
            await logs.write("app.started", message="开始加载首页")
        page_log = logs.bind(page_id=1)
        page_log.success("加载完成，用时 {ms:.1f} ms", ms=12.35)

asyncio.run(main())
```

## 按 Loguru 的习惯写日志

同步和异步共用 `trace()`、`debug()`、`info()`、`success()`、`warning()`、`error()`、`critical()`。动态选择级别时用 `logs.log("INFO", "加载 {}", url)`。这些方法直接返回 `LogReceipt`，两种模式都不用 `await`。`bind()` 返回带字段的日志对象，共用原写进程。

- `logs.info("加载 {url}", url=url)` 支持位置参数和命名参数，采用 Python `str.format` 语法。没有格式化参数时原样记录消息。普通消息在 JSONL 中使用事件名 `app.log`。
- `logs.bind(page_id=1).info("页面就绪")` 会将 `page_id` 写入结构化字段，不会修改原日志对象。格式化参数只用于生成文本，需要单独检索的字段请用 `bind()` 绑定 JSON 值。
- 在 `except` 中调用 `logs.exception("加载失败")` 会以 `ERROR` 级别记录消息和当前异常堆栈。
- 需要固定事件名时，可以写 `logs.info("app.started", message="开始加载", fields={"page": 1})`。首个参数为不带格式占位符的事件名。

## 发布和等待

| 操作 | 同步 Browser | 异步 Browser |
|---|---|---|
| 立即尝试发布 | `logs.info("就绪")` | `logs.info("就绪")` |
| 允许等待写入空间 | `logs.write("app.ready", message="就绪", timeout=5)` | `await logs.write("app.ready", message="就绪", timeout=5)` |
| 确认此前日志已同步 | `logs.flush()` | `await logs.flush()` |
| 查看进度 | `logs.stats()` | `await logs.stats()` |

建议使用 `async with Browser(...)`，进入上下文时已完成写进程启动。直接构造异步 Browser 后立刻调用 `info()`，若写进程尚未就绪会抛出 `RuntimeError`。此时可用 `await logs.write(...)` 等待启动及发布。退出 Browser 上下文会自动排空并关闭，无需逐条 `flush()`。

每个启用日志的 Browser 预分配 16 MiB 共享缓冲区，按记录实际长度使用。普通级别方法会在调用线程格式化、校验并复制一条记录，不等磁盘、终端、发布锁或空闲空间。它们也不会主动让出事件循环。大批量循环应定期让出执行权，避免耗时的自定义格式化。

缓冲区已满或其他线程正在发布时，立即发布可能抛出 `LogBackpressureError`。这条记录尚未发布，`published` 为 `False`，可像上例一样用 `write()` 重试。异步 `write()` 在专用线程池等待。多线程持续写入或需要等待并发发布时可直接用 `write()`。其他 `LogError` 要检查 `stage` 和 `published`，已发布的记录不要重复写。取消异步等待不会撤销已经开始的写入。

## 控制台与文件的保证

- 控制台使用进程的 `stderr`，保留 `stdout` 给程序输出。默认在支持颜色的终端显示绿色时间、青色来源和按级别着色的消息。重定向时默认纯文本。非空 `NO_COLOR` 关闭颜色，重定向时非空且非 `0` 的 `FORCE_COLOR` 可强制启用颜色。`NO_COLOR` 优先。无需安装 Loguru。
- 收到 `LogReceipt` 时，记录已经发布到共享内存。回执中的 `publish_sequence` 仅表示当前 Browser 中的发布顺序。`flush()` 返回本次等待的发布序号。
- **仅控制台**不会创建日志文件或索引。`flush()` 等待标准错误流完成写入，`written` 记录写入进度，`durable` 始终为 0。管道断开或写入长时间阻塞会通过 `LogError` 报告。
- **配置文件后**，`written`、`durable`、`flush()` 都以文件为准。日志不逐条同步。显式 `flush()` 和正常关闭会同步文件。Python 宿主单独异常退出时，存活的写进程继续排空已发布记录并同步。写进程同时终止、磁盘故障或系统断电不在此保证内。文件是普通追加输出，不执行校验和检查或崩溃后尾部修复。
- **同时输出时**，独立线程负责控制台显示。终端堵塞、队列满或管道断开时，文件仍照常写入，部分控制台副本可能跳过。关闭时先完成文件同步，再给控制台最多 200 ms 收尾。`console_dropped` 在运行中记录跳过的副本，关闭后包含所有未确认写完的批次。需要完整记录时请以文件为准。
