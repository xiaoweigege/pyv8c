# Web API 绑定跟踪

用 `trace=True` 在页面内存中记录绑定操作。跟踪默认关闭。调用 `page.read_trace()` 取走一批记录，下一次读取只返回后续事件。

```python
from pyv8c import Browser

with Browser(trace=True) as browser:
    page = browser.new_page()
    page.evaluate("navigator.language", filename="startup.js")
    batch = page.read_trace()
    for event in batch.events:
        print(event.kind, event.interface, event.member, event.value, event.script)
    print("未进入内存缓冲的数量", batch.dropped)
```

这次读取经过 `Window.navigator` 和 `Navigator.language` 两个 getter。第一个值含原生对象身份，第二个值为当前语言。读取 `event.interface` 可看到声明接口，`event.receiver` 描述实际接收者。

## 先看报告，再读明细

`page.trace_report()` 汇总本页上次读取后仍在内存中的记录。它不消费事件、不刷新文件、不触发 Python 回调，也不会重置 `profile.web_api_overrides.diagnostics()`。异步页面使用 `await page.trace_report()`。

```python
from dataclasses import asdict
import json

from pyv8c import Browser

with Browser(trace=True) as browser:
    page = browser.new_page()
    page.evaluate("""
        for (let i = 0; i < 3; i++) {
            document.createRange();
        }
    """, filename="startup.js")

    report = page.trace_report(limit=None)
    for group in report.groups:
        event = group.sample
        if event.outcome == "throw" or event.route in ("unimplemented", "unimplemented_promise"):
            print(group.count, event.script, event.interface, event.member, event.route)
    # 3 startup.js Document createRange unimplemented
    print(json.dumps(asdict(report), ensure_ascii=False))
    batch = page.read_trace()
    assert len(batch.events) == report.total
```

`TraceReport` 的统计范围是配置过滤后留在内存的事件。每次查询在页面 owner 上运行一次，不保存另一份历史。需要完整记录时请分批读取，或开启 JSONL 文件输出。

| 字段 | 含义 |
|---|---|
| `total`、`dropped` | 本批已保留的事件数、因容量限制未保留的事件数。下列统计仅计入前者。 |
| `unimplemented` | 实际走 `unimplemented` 或 `unimplemented_promise` 的调用次数。构造器缺少 `new` 时的 `illegal_constructor` 单独归类。 |
| `exceptions` | 绑定同步抛错的次数。包括 JS 捕获的错误及 `throw null`，不含 Promise 后续拒绝。正常[占位调用](IDL.md#未实现成员)记录为 `return`，不会增加异常数。 |
| `probes` | 深度模式的属性探针记录数，一次 JS 操作可能触发多个探针。 |
| `group_count`、`groups` | 完整分组数及本次返回的分组。每个 `TraceGroup` 含 `count` 和首条原始事件 `sample`。 |

按 Realm、文档代次、脚本、接口、成员、操作、调用路径和结果类别分组。不同参数、对象、返回值或错误消息可以归入同一组，具体差异可查原始批次。次数多的组排在前面，次数相同时按首次出现顺序排列。默认最多返回 50 组，`limit=0` 仅返回统计，`limit=None` 返回全部组。限制分组数不会改变总数。排查低频异常时可用 `limit=None`，避免高频正常调用占满前 50 组。

## 选择要观察的调用

```python
from pyv8c import Browser, TraceConfig

config = TraceConfig(
    scripts=["*/app*.js*", "local.js"],
    interfaces=["Document", "Navigator"],
    events=["get", "method"],
    output="trace.jsonl",
    callback=lambda event: print(event.sequence, event.member),
)
with Browser(trace=config) as browser:
    profile = browser.new_profile()
    page = profile.new_page(trace=False)
    page.trace = True
    page.evaluate("document.title", filename="local.js")
    page.flush_trace()
```

Browser、Profile、Page 依次继承配置。布尔值只控制开关，传入新的 `TraceConfig` 会替换全部配置。同步 Page 支持 `page.trace` 和 `page.set_trace(bool)`。异步接口使用同名方法并等待结果。

```python
import asyncio
from pyv8c.async_api import Browser

async def main():
    async with Browser() as browser:
        page = await browser.new_page()
        await page.set_trace(True)
        await page.evaluate("new DOMRect(1, 2, 3, 4).width", filename="local.js")
        await page.set_trace(False)
        print((await page.read_trace()).events)

asyncio.run(main())
```

| 参数 | 行为 |
|---|---|
| `mode`、`enabled` | 默认 `"bindings"`，可显式选择 `"deep"`。配置默认开启。关闭采集后已记录的事件仍可读。 |
| `scripts` | 按当前调用栈中的脚本名或 sourceURL 匹配，区分大小写。星号可匹配零个或多个字符，问号匹配单个字符。匹配包含查询串。启用该过滤后忽略无名脚本。 |
| `interfaces` | 绑定按成员声明接口精确匹配。属性探针按实例接口精确匹配，例如当前 HTML 文档用 `HTMLDocument`。 |
| `events` | 绑定可选 `get`、`set`、`method`、`construct`。深度模式还支持 `has`、`descriptor`、`define`、`delete`。 |
| `routes` | 可按 `environment`、`global_reference`、`rust_value`、`rust_dictionary`、`rust_effect`、`rust_service`、`rust_data`、`python_override`、`fixed_override`、`illegal_constructor`、`unimplemented`、`unimplemented_promise` 或深度模式的 `property` 筛选。 |
| `max_string_length` | 默认 4096，允许 1–65536 个 UTF-16 码元。超过限制的值会截断。 |
| `buffer_size` | 默认 8192 条，允许 1–1000000 条。每页另有 16 MiB 快照计费上限，按先到顺序保留。导出文本、Python 对象与分配器开销另计。 |
| `output` | 可选 JSONL 路径。Rust 在 owner 上按追加方式缓冲写入，读批次或关闭时刷新。磁盘速度会影响开启文件输出的页面。 |
| `callback` | 可选同步函数，每次接收一个 `TraceEvent`，仅在读取或显式关闭时批量交付。 |

四组过滤条件之间取交集，组内任一条匹配即通过。允许单个字符串或字符串序列，空序列表示该组不限制。外部经典脚本使用重定向后的 URL，内联脚本使用文档 URL。同步 `evaluate`、`submit` 和异步 `evaluate` 可传关键字 `filename`。脚本名超过 16384 个 UTF-16 码元时按无名处理。

## 深度属性跟踪

需要排查页面如何探测属性时，在建页前指定 `mode="deep"`。下面的例子只跟踪 DOMRect 实例的属性查询。

```python
from pyv8c import Browser, TraceConfig

with Browser() as browser:
    page = browser.new_page(trace=TraceConfig(
        mode="deep", interfaces="DOMRect", events=["has", "descriptor"],
    ))
    page.evaluate("""
        const r = new DOMRect();
        'x' in r;
        Object.getOwnPropertyDescriptor(r, 'x');
    """, filename="check.js")
    print([(e.kind, e.member, e.value) for e in page.read_trace().events])
    # [('has', 'x', True), ('descriptor', 'x', False)]
```

`x` 在原型上。查询原型链可找到它，实例自身没有这个描述符。两次查询都不会执行 getter。

深度模式保留绑定事件。额外的属性事件用 `route="property"` 和 `outcome="probe"` 标记，记录 V8 交给拦截器的操作。只看这些事件可设置 `routes="property"`。V8 在赋值、定义属性时也会发起查询，一条 JS 语句可能产生多条事件。例如 `Object.hasOwn` 也可能触发 `has` 探针，探针沿原型链得到的预览值不代表该表达式最终的返回值。

| 操作 | `value` 的含义 |
|---|---|
| `has` | 从挂有探针的对象沿原型链检查真实属性是否存在。遇到 Proxy、TypedArray、模块命名空间或检查超过 128 层时用 `{"type": "unknown"}` 表示无法安全判定。 |
| `descriptor` | 当时是否存在自有属性。只给出布尔值，不执行访问器。 |
| `get` | 自有数据属性的值摘要。跳过访问器、未解析的延迟构造器和缺失属性。IDL getter 仍由绑定入口记录。 |
| `set`、`define` | 尝试写入或定义的数据值。缺少数据值时显示 `unknown`。对已有访问器的赋值由原来的访问器处理。 |
| `delete` | 删除尝试。探针不知道最终是否成功，值为 `unknown`。 |

- 只给选中的 Window 和 IDL 实例模板安装探针。普通 JS 对象、构造器和原型对象自身、Symbol 键不挂探针。数字索引用十进制字符串表示。键名最多保留 4096 个 UTF-16 码元，超出时标记 `truncated`。
- 探针的 `receiver` 和 `realm_id` 指向持有探针的对象及其创建环境。沿原型链访问或使用 `Reflect.get` 的第三个参数时，JS 最终接收者可以是另一个对象。
- `enabled=False` 可以预装探针并暂缓采集。切换 `page.trace` 保留原模式和已有模板。需要恢复普通模板时，新建页面并传入 `TraceConfig(mode="bindings", enabled=False)`。
- **V8 限制**。带拦截器的实例会拒绝 `Reflect.preventExtensions`，`Object.preventExtensions`、`Object.seal`、`Object.freeze` 可能抛出 TypeError。暂停记录不会移除拦截器。此类场景请用普通模式复核，或通过 `interfaces` 限定探针。普通模式和未选中实例不受此限制。
- 高频全局变量读写也会记录。建议先限定接口、操作和脚本，分批读取并检查 `dropped`。

## 交付与结果

- `read_trace()` 和 `flush_trace()` 均消费缓冲、刷新文件、交付回调并返回 `TraceBatch`。显式关闭会交付剩余回调。只用内存模式时，请在关闭前读取。内存溢出时 `dropped` 记录本批未保留的数量，文件仍独立写入。
- 回调在读取线程或异步事件循环执行。异步关闭可能在关闭线程交付。回调异常会记录到 Python 日志。同线程对同一页面的递归读取不会再次派发回调。共享回调应考虑多页面并发。
- `sequence` 按本页记录顺序递增。绑定在调用完成后记录，属性探针在操作发生时记录。`depth` 表示嵌套的已选绑定调用层数。`timestamp_ns` 从本页跟踪器创建开始计时。结合 `page_id`、`realm_id`、`generation` 区分页面和文档。导航保留配置和已捕获的记录。
- setter 记录输入，方法和构造器最多保留前 16 个实参。复杂对象只做摘要，原生包装器可有页内对象 ID。超过有符号 64 位的 BigInt 只记录类型。检查 `truncated` 判断截断。普通 JS 对象没有跨事件身份保证。
- 通过 `outcome` 区分正常返回和同步抛错，包括 `throw null`。JS 的 null 对应 Python 的 None，undefined 使用带 type 字段的摘要。Promise 只记录返回当时的类型。被终止的未完成调用不发出成功事件。
- 对名为 `cookie`、`password`、`authorization`、`setRequestHeader` 的成员隐藏参数和值。其他字符串和脚本 URL 可能包含原文。
- 普通模式只覆盖进入统一绑定入口的调用。纯 V8 内建函数内部的操作和独立迭代器的 `next()` 没有单独的绑定事件。IDL 别名复用目标调用槽。

实现入口见 [V8 观测](../src/cpp/bridge/trace.cpp)、[Rust 记录器](../src/rust/bindings/src/trace/mod.rs)、[报告聚合](../src/rust/bindings/src/trace/report.rs) 和 [Python 配置](../src/pyv8c/trace.py)。
