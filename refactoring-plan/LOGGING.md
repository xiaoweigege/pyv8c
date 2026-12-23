# 可靠运行日志：Python 接口与持久化协议

**状态：L1–L8 已完成。** 采用 `tracing` + Browser 级 Rust `LogContext` + 独立 writer sidecar。默认 Loguru 风格文本，JSONL 可选。生产目标是在完整记录发布进共享内存后立即返回；独立 writer 在宿主异常退出后排空已发布记录，并在关闭时同步文件。范围限于运行日志，不改变 Web API、Trace 或 JS Console 的语义。最终 wheel 已通过 Python 3.15/3.15t 全量测试、宿主强退恢复和 Chrome 145/154 本地 fixture 对照。

## 一、先定义成功

**Page owner 把完整事件发布进共享环后继续执行；普通页面操作不等待文件写入或同步。** 日志 API 的 `write()` 在发布成功后返回。只有显式 `flush()` 和 Browser 正常关闭才等待 writer 完成文件同步；宿主异常退出时由存活 writer 监视宿主句柄并排空已发布记录。

| 状态 | 确切含义 | 故障时的边界 |
|---|---|---|
| 产生 | 通过级别策略，正在构造结构化记录 | 尚未发布。宿主在原子发布前退出时，该条不在保证范围 |
| 已发布 `published` | 记录完整写入由 Host 和 writer 共同持有的共享槽，并以 release store 发布 | 宿主单独退出后，仍存活的 writer 负责排空并在结束时同步 |
| 已写入 `written` | writer 已把记录追加到 OS 文件缓存，已释放共享槽 | 进程级 host crash 由独立 writer 保护；整机掉电前仍未必稳定 |
| 已同步 `durable` | 显式 flush 或关闭时，正文和必要索引同步成功 | 在文件系统和设备履行同步写入契约的前提下，可在重启后读取 |

`write()` 成功只表示完整事件已发布进共享环；不表示磁盘已同步。保证范围是“完整发布后，Python Host 单独异常退出且 writer 仍存活，日志不丢”。writer 自身退出、Host 与 writer 同时被杀、系统断电发生在最终同步前，仍可能损失已发布但尚未同步的数据。不会用 Python `atexit` 作为保证。

### 对外可见的边界

- `evaluate`、`goto`、`request`、`replace_document`、建页等正常结果不等待日志 writer。事件完成后由 Rust 发布；日志故障只影响日志 API 的状态和显式 `flush/close`，不伪装成 JS 异常或回滚已发生副作用。
- `browser.logs.flush()` 固定调用时的已发布位置，通知 writer 写出该屏障前的正文与索引并执行一次同步；不等待未来定时器、在途网络或尚未发布的记录。
- 多页面、Worker、网络任务与 Python 显式记录共用 Browser writer，按发布序号 FIFO。发布后只持有普通数据，不跨线程传 V8/DOM/Python 对象。页面退役不关闭 Browser writer。
- Browser 正常关闭时先拒绝新工作，再结束页面、Profile、网络和 Python 收尾回调，最后封口日志、排空、同步并关闭 writer。进程异常退出由 writer 通过宿主进程句柄执行相同的排空和最终同步。
- 框架记录通过不等待文件 I/O 的发布路径交接；应用显式 `write()` 在共享槽发布后返回。满环时只等待 writer 释放槽，不静默丢弃。日志故障保存在 `stats()`，由显式 `flush()` 和 `close()` 报告，不覆盖原业务异常，也不回滚已发生的 JS 或网络副作用。

## 二、Python 接口

沿用 `TraceConfig` 的不可变、仅关键字配置风格。仅在 Browser 选择输出。Profile、Page、iframe、Worker 继承同一写入器，按 ID 区分，不为每个页面再开文件。同步和异步版本用同名入口；从 `pyv8c` 导出公共类型，从 `sync_api` / `async_api` 选 Browser。

```python
from dataclasses import dataclass
from os import PathLike
from typing import Literal

# 拟议类型签名；字段值只接收可编码的有限 JSON 值。
type LogLevel = Literal["DEBUG", "INFO", "WARNING", "ERROR"]
type Json = bool | int | float | str | list[Json] | dict[str, Json] | None

@dataclass(frozen=True, slots=True, kw_only=True)
class LogConfig:
    output: str | PathLike[str]
    level: LogLevel = "INFO"
    format: Literal["loguru", "jsonl"] = "loguru"

@dataclass(frozen=True, slots=True)
class LogReceipt:
    event_id: str
    publish_sequence: int

@dataclass(frozen=True, slots=True)
class LogStats:
    state: Literal["starting", "open", "closing", "closed", "failed"]
    published: int
    written: int
    durable: int
    pending_records: int
    last_sequence: int
    backpressure_count: int
    last_error: str | None

# Browser(..., log: LogConfig | None = None)；同步 browser.logs: Logs | None
class Logs:
    def write(self, event: str, *, message: str = "", level: LogLevel = "INFO",
              fields: dict[str, Json] | None = None, timeout: float = 30) -> LogReceipt: ...
    def flush(self, *, timeout: float = 30) -> int: ...
    def stats(self) -> LogStats: ...
```

- `log=None`：不启动日志进程，不创建文件，不安装 subscriber，保留现有告警。传 `LogConfig` 时按本地绝对路径打开、独占写并允许外部只读；创建不存在的父目录。格式显式选择，默认为 Loguru，不根据后缀暗中切换。打开失败、路径被另一个 Browser 占用或 writer 握手失败时，Browser 构造失败，绝不退回到进程内写入。不同 Browser 的路径和上下文隔离。
- `level` 只选择框架自动产生的事件；未入选的事件在构造前过滤。显式 `write` 是必须入账的应用事件，低于自动级别也要提交。业务字段只进 `fields`，不可伪造顶层 ID。拒绝非法级别、非有限数字、循环值、非字符串键和超长输入；不隐式调用用户对象的 `str/repr`，不静默截断。首版单事件编码上限拟为 64 KiB，须在 L1 用真实样本校准。
- `LogReceipt` 为不可变的 `(event_id, publish_sequence)`，表示事件已完整发布。`flush` 返回该屏障对应的文件 sequence，表示已经同步；空新文件为 0。`LogStats` 是只读快照，含 `state`、`published`、`written`、`durable`、`pending_records`、`backpressure_count` 和 `last_error`；`stats()` 不触发 I/O，关闭后仍可读。
- 同步 `write` 释放 GIL 后等待共享槽发布，不等磁盘；异步为 `await logs.write(...)`，取消只取消当前等待者。`flush` 明确等待文件同步，二者都不能从 owner、loader、interceptor 或 Web API override 回调里同步调用，沿用 `guard()`。Python 用户记录调用同一 Rust LogContext，不由 Python 逐条接收原生事件。
- `LogError(NativeError)` 暴露 `stage`（open / publish / write / sync / recovery / writer_exit）、`output`、published / written / durable 位置和系统错误码。发布返回错误时，不对已发布记录做自动重试；失败可能发生在发布标记之后的唤醒步骤，错误对象须标明记录是否已发布，避免重复。

### 文件格式

默认给人阅读，`format="loguru"`。`format="jsonl"` 显式选择 JSON Lines；不按文件后缀推断格式。两种格式使用同一套结构化事件和发布顺序。

```python
from pyv8c import LogConfig

human = LogConfig(output="C:/logs/browser.log", level="DEBUG")
machine = LogConfig(output="C:/logs/browser.jsonl", format="jsonl")
explicit = LogConfig(output="C:/logs/session.txt", format="loguru")
```

`loguru` 对齐 Loguru 0.7.3 默认无色文件模板 `{time:YYYY-MM-DD HH:mm:ss.SSS} | {level: <8} | {name}:{function}:{line} - {message}`。例如（模拟来源）：

```text
2026-12-23 10:15:00.000 | INFO     | __main__:run:12 - 开始加载页面
2026-12-23 10:15:00.007 | DEBUG    | pyv8c.network:request:86 - GET /index.html 200
2026-12-23 10:15:00.015 | WARNING  | pyv8c.bindings:call:323 - AudioContext.constructor is not implemented
2026-12-23 10:15:00.021 | INFO     | __main__:run:16 - 页面加载完成
```

- 由 Rust 写进程按事件产生时间渲染本机时间，毫秒精度，级别左对齐至 8 列，UTF-8、LF、无颜色。Python 显式写入取用户调用点，Rust 模块将 `::` 显示为 `.`，函数名由记录点提供；拿不到时用 `-`，不编造行号、不展开调用栈。无需安装 Python Loguru，首版不解释任意 Loguru 模板。
- 有 `message` 时显示原文，否则显示 `event`。非空 `fields` 以稳定顺序附在消息后，如 `language="zh-CN" task_id=123`，值使用 JSON 转义。文件中不显示内部序号、校验码或 IPC 信息。允许多行异常，恢复不靠数换行。JSONL 仍保留完整的结构化字段，适合程序查询。
- 对已存在的文件按原格式续写；格式冲突、其他程序创建的普通日志、与 Trace 或另一个写入器的路径冲突都要明确报错。切换格式使用新路径，避免两种记录混写。Trace 的文件格式不受此选项影响。

### 同步示例

```python
from pathlib import Path
from pyv8c import Browser, LogConfig, LogError

config = LogConfig(output=Path.home() / "pyv8c-logs" / "browser.log", level="INFO")
try:
    with Browser(log=config) as browser:
        assert browser.logs is not None
        page = browser.new_page()
        value = page.evaluate("navigator.language")
        # 页面操作不等待磁盘；write 返回时应用记录已发布。
        receipt = browser.logs.write("app.language_read", fields={"language": value})
        print(receipt.event_id, receipt.publish_sequence)
        print(browser.logs.stats().pending_records)
except LogError as exc:
    print(exc.stage, exc.output, exc.last_sequence)
    raise
```

### 异步示例

```python
import asyncio
from pathlib import Path
from pyv8c import LogConfig
from pyv8c.async_api import Browser

async def main():
    config = LogConfig(output=Path.home() / "pyv8c-logs" / "parallel.log")
    async with Browser(log=config) as browser:
        assert browser.logs is not None
        pages = await asyncio.gather(*(browser.new_page() for _ in range(8)))
        values = await asyncio.gather(*(p.evaluate("1 + 1") for p in pages))
        await browser.logs.write("app.batch_done", fields={"pages": len(values)})
        # 业务检查点需要包含其他页面已交接的后台事件时才调用。
        sequence = await browser.logs.flush(timeout=5)
        print(sequence, browser.logs.stats().state)

asyncio.run(main())
```

### Python logging / Loguru 的可选联动

首版 `logs.write` 是 Python 业务日志的可靠发布入口。标准库 logger 可继续独立显示；不自动接管 root logger。需要统一展示时，只从已写入或已同步区间读取，展示端异常不能改写源文件。Rust 热路径不逐条调用 Python。Trace 和 JS Console 保持各自语义。

## 三、执行路径与所有权

```mermaid
sequenceDiagram
    participant P as Python 调用者
    participant H as Rust Host / 操作票据
    participant O as Page owner
    participant W as 独立 Rust 写进程
    participant N as Host 完成协调器
    P->>H: evaluate (原始 deadline)
    H->>O: 已预留日志额度的任务
    O->>H: 构造普通数据事件
    H->>W: 发布到共享环并通知
    H-->>O: publish 返回后继续 JS/任务
    W->>W: 按序批量写文件，不逐条 sync_all
    P->>H: 显式 logs.flush() 或 Browser.close()
    H->>W: 发布文件屏障/关闭控制消息
    W->>W: 排空至屏障并同步文件
    W-->>H: durable sequence 或 writer 错误
    H-->>P: flush / close 完成
```

### 1. 日志生产

- 按 Browser 创建 Rust 日志上下文，向 Profile、Page、Worker 和网络任务分发轻量 `LogPort`。Page owner 使用单生产者通道；并发网络任务和 Python 来源按生产者领取独立通道或独占块，随任务迁移显式传上下文，不跨 `await` 持有线程局部 span guard。通道 ID 含代次，旧确认不能命中新使用者。
- 事件模型：`event_id = (run_id, producer_id, local_seq)`、文件 `sequence`、UTC 时间、进程内单调时间、级别、模块、事件、消息、可选 Browser / Profile / Page / Worker / Realm / 文档代次 / 操作 ID 和业务字段。操作编号仅在所属 owner 内唯一。由 Host 提供稳定的页面身份，复用或显式映射现有 [Trace page_id](../src/rust/bindings/src/trace/mod.rs)，禁止直接推断两套计数器相等。默认不采集源码、请求体、Cookie、授权头或完整 URL 参数。
- `tracing` 负责结构化事件和上下文。必记事件使用有返回值的 `LogPort::publish(...) -> Result<Position, LogError>`，与自定义 Layer 共用一个事件编码入口；同一条只写一次。Layer 失败必须让当前操作或后台任务知道，不能依赖 `info!` 返回、线程局部“最后一次错误”或全局 subscriber。普通诊断的级别选择在发布前完成，不再二次过滤。禁用时避免格式化与 IPC。
- 引擎 DLL 与 Host 各自链接 Rust，全局 subscriber 不会自动共享。为 [Engine 创建参数](../src/abi/host.h) 增加可空的通用日志发布回调和 Host 所有的不透明上下文，生命周期从创建至 `nr_engine_destroy` 返回；创建失败也要解除引用。回调只借用本次普通数据、复制到预留槽、返回状态，不执行 JS/Python，不跨 DLL 留存指针、Rust trait object 或释放对方分配的内存。内部 ABI 同步升版和检查布局；公开 SDK 暂不新增配置，未配置时保持现有行为。
- C++ 只在 [脚本执行处](../src/cpp/bridge/realms.cpp)交回原有异常状态和已取得的文本，Rust 决定事件、级别和作用域。沿用 [未实现成员首次告警](../src/rust/bindings/src/call.rs) 的已有粒度和独立计数，不把每次访问变成必记事件。后台任务错误从 [run_task](../src/rust/host-client/src/owner.rs) 接入。不要从日志再触发 getter、递归记录日志故障或把正常关闭伪装成 JS 错误。

### 2. 交接与落盘

- 先在独立工程验证 **每个启用日志的 Browser 一个轻量原生写进程**。它不初始化 Python、V8、网络或 Chrome。由 Host 在启动阶段传递受限的共享内存、唤醒事件、父进程同步句柄，校验协议版本和会话身份，等写进程独占打开文件、完成恢复、预分配和握手之后才开放页面。异步构造不能在 event loop 同步等握手：在 `__aenter__` 或首次异步调用共用同一个初始化结果。
- 使用固定上限、预先触页的共享内存块。每个发布在槽满时序列化；填完长度、代次、序号、载荷与校验后，用跨进程安全的原子 store 发布，再发唤醒。唤醒可合并，位置才是事实源。writer acquire 读取完整槽，批量写正文和索引；两者写成功后就可归还共享槽，不等 sync_all。对齐、内存顺序、未唤醒时宿主退出、满环背压与环回代次都要验证。
- 写进程同时等待读事件和宿主进程句柄。宿主退出时，先扫描所有已发布位置，排空并同步后自行退出，不依赖 Python 的 `atexit` 或最后一次唤醒。若部署环境会把写进程与宿主一起终止，必须明确该部署的故障范围；要求独立存活但无法建立时启动失败，不能静默切回进程内缓冲。独立进程会增加启动、内存和打包开销，L2 先测再纳入 wheel。
- 文件由一个 writer 独占。按共享环发布序号 FIFO 分批，限制单批字节数。JSONL 每行保存版本、file sequence、event ID、事件和 CRC。Loguru 风格直接写纯文本，并用 `.idx` 保存文件身份、sequence、偏移、长度和校验。单批先写正文、再写索引；二者写成功后才释放槽。正常运行不逐批同步，显式 flush 和 writer 结束时才依序同步正文、索引并推进 durable waterline。
- JSONL 在每行内保存格式版本、序号、事件 ID 和可校验记录；Loguru 风格直接写纯文本，不先写 JSONL 再转存。配套索引保存文件身份、事件 ID、序号、偏移、字节长度及校验信息。先写正文、再写索引，二者完整写入后槽位可复用。只在显式 flush 或 writer 结束时同步文件和索引。
- 重新打开时核验连续序号与记录完整性。只有能确定是未完成尾部才隔离保留并恢复有效前缀；中段损坏或无法无歧义恢复时拒绝追加。文件可能多出 writer 已写但尚未同步的完整记录。
- writer 失败时 Host 锁定日志故障，报告最后 published / written / durable 位置，不复用可能含歧义的槽，也不静默回退到进程内 sink。writer 自身故障不受 host-only crash 保证保护。

### 3. 发布顺序、flush 与错误

1. 共享环的全局发布序号是 Host 接受顺序，writer 按序消费。多个 Page、Worker、网络线程和 Python 调用共用 Browser writer；单次 publish 完成后返回 receipt，不等待 writer 读槽或磁盘。
2. flush 固定调用时已发布的最高序号。它在控制通路发布屏障，writer 完成该位置之前的文件写入，再同步正文和索引，最后回报 durable file sequence。与 flush 重叠的后续 publish 不扩大原屏障。
3. Page 操作、网络任务、JS 完成和 Python OperationHandle 不加入日志等待阶段。日志发布错误通过日志状态和显式 Logs API 报告，不伪造 JS 异常、不回滚副作用，也不改变正常操作成功语义。
4. publish 返回错误必须明确记录是否已经执行原子发布；若唤醒失败但 publication 已完成，调用方不得盲目重试造成重复。writer 故障后不复用共享槽；stats、flush 和 close 提供最后 published / written / durable 序号及系统错误。
5. writer 掉线、缓冲区满和关闭使用独立控制通路。取消某个 Python waiter 不撤销已发布事件；async write 可将发布等待放到 executor，async flush 与 close 用 shield 保持底层操作继续。Page owner 不等待磁盘同步。

## 四、背压与生命周期

有限共享环意味着满载时不能同时保证 producer 永不等待、日志不丢和内存有界。首版不静默丢事件：publish 只等共享槽可复用，不等磁盘 sync；所有日志事件都有最大编码长度和带上限的 ring。高水位时生产者依序等待 writer 释放已写槽，控制关闭/终止消息使用独立事件，不能被普通日志挤占。统计 backpressure 次数和最长等待；不能在 owner 上执行文件 I/O。

宿主故障保证止于 release store 已发布的完整槽。宿主尚在构造事件或共享环发布前死亡的事件不在承诺内。writer 存活时监视宿主进程句柄，宿主死亡后排空全部发布槽，再同步正文与索引并退出。Writer sidecar 在不允许 breakaway 的外层 Windows Job 中启动失败；不能改为不可靠进程内 writer。writer 自身崩溃或整机掉电需要单独报告，不能宣称已覆盖。

正常关闭顺序：Browser 标记 closing 并拒绝新工作；关闭 Page、Profile、Worker、Owner 和网络；运行关闭时已排队的用户 Trace 收尾回调；封口日志、等待 writer 排空并最终同步；释放共享映射和进程句柄；最后关闭 V8 platform。所有 writer wait 都在 Python 调用方或 async closer executor，不在 owner、V8、platform 时钟或持有 Browser/Profile 锁时。多次 close 共用同一结果；取消异步 waiter 不撤销底层关闭。

## 五、实施进度与验收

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

## 六、L3–L8 验收记录

最终 wheel 为 `build/runtime-ninja/wheels/pyv8c-0.1.0-cp315-abi3.abi3t-win_amd64.whl`（SHA-256 `4d0927d42c636908086eefa3918029b1c6524e39e390cb6c9226eff3fb2c4a0c`）。`build/runtime-ninja/python-verification.json` 显示标准 Python 3.15 与 free-threaded 3.15t 各 28 个测试通过；同一 wheel、同一 `_pyv8c.pyd` 和 `pyv8c-log-writer.exe` 已完成 PyO3、SDK、布局和依赖审计。完整构建还通过 Rust workspace/Clippy、3 组 C++ 测试和 2 组 SDK 测试。

最终 wheel 的双 ABI 日志矩阵结果保存在 `build/log-l8/final-315.json` 与 `build/log-l8/final-315t.json`。两种格式的单条和 256 条宿主强杀场景均按序恢复、CRC/索引校验通过，报告 `complete=true`。最终四轮压力结果同样保存在这两个文件：发布、端到端排空、P95、CPU、内存、关闭时长和 backpressure 均被记录。Loguru 发布模式的四轮汇总中，3.15 在 1/16/64 生产线程下约为 133.8k/54.6k/55.7k 条每秒，P95 为 8.6 μs/403 μs/2.13 ms；3.15t 约为 122.5k/247.8k/228.1k 条每秒，P95 为 9.1 μs/145 μs/741 μs。writer 峰值私有内存约 1 MiB；宿主峰值约 76 MiB（3.15）和 124/183/331 MiB（3.15t）。这些是当前机器上发布压力探针的四轮数据，不代表完整页面吞吐。Chrome 对照保存在 `build/log-l8/chrome-final/154.0.8030.0/` 和 `build/log-l8/chrome-final/145.0.7632.162/`；同 wheel 上分别 917 和 896 个接口的本地页面、事件、微任务、定时器、资源、布局、存储、Canvas、SVG 等 fixture 结果一致。

本轮未把强杀场景扩展为 writer 与 Host 同时被杀，也未声称系统掉电时不丢数据；这两类故障仍在协议保证范围之外。

实现依据是 [架构红线](../AGENTS.md) 和 [开发规范](../docs/DEVELOPMENT.md)。日志未配置时不创建文件或 sidecar；启用时未匹配 writer 协议、无法启动 sidecar 或不能得到 release publication 都必须明确失败，不能静默切换到其他保证级别。

