# 快速上手与 Python API

## 安装与运行环境

当前目标平台为 Windows x64，支持 CPython 3.15 和 3.15t，同一个 wheel 可用于这两种解释器。将 `<wheel路径>` 替换为实际产物：

```powershell
python -m pip install "<wheel路径>"
```

运行时使用 wheel 内的引擎和资产，无需安装 Chrome。Chrome 只用于采集和对照；源码构建见[开发规范](development/DEVELOPMENT.md)。

## Browser、Profile 与 Page

| 对象 | 用途与共享范围 |
| --- | --- |
| `Browser` | 固定 IDL 和 TLS 预设目录，提供环境与网络默认值，管理日志和 Profile |
| `Profile` | 隔离环境覆盖、Cookie、网络会话和连接池；同源页面共享 localStorage |
| `Page` | 执行脚本、导航与发起宿主请求；顶层页面分别持有 sessionStorage |

```python
from pyv8c import Browser

with Browser() as browser:
    with browser.new_profile() as profile:
        page = profile.new_page()
        print(page.evaluate("globalThis === window"))  # "true"
```

`browser.new_page()` 在默认 Profile 中建页，多次调用会共享该 Profile。显式新建 Profile 可隔离会话。关闭父对象会关闭其子对象；使用 `with` 或显式 `close()` 释放资源，关闭中的对象不再接受新工作。

## 执行 JavaScript

`evaluate(source, timeout=30, filename=None)` 返回 JavaScript 结果的字符串表示。需要 Python 对象时，在 JS 中使用 `JSON.stringify` 再解析：

```python
import json
from pyv8c import Browser

with Browser() as browser:
    page = browser.new_page()
    value = page.evaluate(
        "JSON.stringify({title: document.title, language: navigator.language})",
        timeout=5,
        filename="startup.js",
    )
    print(json.loads(value))
```

`timeout` 以秒为单位，限制执行预算；`filename` 用于异常位置和 Trace 脚本过滤。JS 异常及运行时失败通过 `pyv8c.NativeError` 报告。一个 Page 中的全局状态可用于后续执行；导航会替换文档。

## 页面导航与宿主请求

```python
from pyv8c import Browser

with Browser() as browser:
    page = browser.new_page()
    page.goto("https://example.com/", timeout=15)
    print(page.evaluate("document.title"))
    response = page.request("https://example.com/", timeout=10)
    print(response.status, response.url)
    print(response.body.decode("utf-8", errors="replace"))
```

`goto()` 支持 `about:blank` 与 HTTP(S)，在顶层页面 load 回调结束后返回。HTML 完整缓冲后解析，支持经典脚本及 iframe；详见[功能范围](FEATURES.md#文档与脚本)。

`request()` 返回 `Response(status, body, headers, url)`，正文为 `bytes`，响应头为 `(名称, bytes值)` 元组序列，`url` 为最终 URL。它与页面共享 Profile 网络会话，但不套用页面脚本的 CORS 规则。可传 `method`、`headers`、`body` 和 `timeout`；当前仅支持默认 `credentials="include"` 和 `cors_origin=None`。

```python
response = page.request(
    "https://example.com/",
    method="POST",
    headers=[("Content-Type", "application/json")],
    body=b'{"value":1}',
    timeout=10,
)
```

连接和读取超时、代理、TLS 等由 [Transport](NETWORK.md) 配置。操作超时以秒计，Transport 的 `*_timeout_ms` 以毫秒计。

## 异步调用与取消

异步入口使用 `async with` 和 `await`；配置字段与同步入口一致。属性读取以及显式 Web API 覆盖登记无需 await。

```python
import asyncio
from pyv8c.async_api import Browser

async def main():
    async with Browser() as browser:
        async with await browser.new_profile() as profile:
            page = await profile.new_page()
            print(await page.evaluate("1 + 1", timeout=5))

asyncio.run(main())
```

同步 API 还提供 `page.submit()` 与 `page.submit_request()`，返回 `OperationHandle`。调用 `result(timeout=...)` 同步等待、`await handle.wait()` 异步等待，或 `cancel()` 请求取消。等待期限与提交操作时指定的执行期限分别处理；`result()` 的等待超时不替代显式取消。

## 网络扩展点

`browser.new_profile(loader=..., interceptor=...)` 接受显式注册的 Python 回调。回调输入为 `Request(url, method, headers, body)`，返回 `Response` 或 `None`。普通网络请求无需 Python 回调。下面用 loader 提供本地响应：

```python
from pyv8c import Browser, Response

def load(request):
    return Response(200, b"<title>local</title>", (("Content-Type", b"text/html"),))

with Browser() as browser:
    with browser.new_profile(loader=load) as profile:
        page = profile.new_page()
        page.goto("https://example.test/")
        print(page.evaluate("document.title"))
```

这些 hook 是同步回调；异步 Browser 同样使用此回调约定。接口字段及类型见 [network.py](../src/pyv8c/network.py)。

环境配置和 Web API 显式覆盖见[环境与接口配置](ENVIRONMENT.md)；日志与问题定位见[运行日志](LOGGING.md)和 [Trace](TRACE.md)。
