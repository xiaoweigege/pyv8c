# pyv8c

pyv8c 是通过 Python 运行 JavaScript 和浏览器 Web API 的运行时。它使用 V8 执行脚本，提供隔离的浏览器配置、页面、HTTP(S) 请求、DOM、Cookie、TLS 配置、日志与 Web API 跟踪，支持同步和异步调用。

当前支持 Windows x64、CPython 3.15 和 3.15t。安装本地构建的 wheel 后即可使用，运行时不需要启动 Chrome。

## 快速开始

```python
from pyv8c import Browser

with Browser() as browser:
    page = browser.new_page()
    print(page.evaluate("1 + 1"))  # 字符串 "2"
    print(page.evaluate("navigator.language"))
```

`Browser` 管理运行配置，`Profile` 隔离 Cookie、连接池和存储，`Page` 执行脚本或导航。`browser.new_page()` 使用默认 Profile；需要隔离会话时调用 `browser.new_profile()`。使用上下文管理器关闭资源。

异步调用使用 `pyv8c.async_api.Browser`：

```python
import asyncio
from pyv8c.async_api import Browser

async def main():
    async with Browser() as browser:
        page = await browser.new_page()
        print(await page.evaluate("JSON.stringify({answer: 42})"))

asyncio.run(main())
```

## 主要功能

| 功能 | 说明 |
| --- | --- |
| JavaScript | V8 执行、Promise、定时器、执行超时与取消 |
| 页面 | HTTP(S) 导航、HTML、经典脚本、iframe、DOM 查询和修改、事件与 MutationObserver |
| 网络 | 宿主请求、页面 Fetch 与异步 XHR、Cookie、代理、HTTP/2 和 TLS 1.2/1.3 |
| TLS | JSON 预设目录、套件及扩展配置，内置 `chrome145`、`chrome154`、`chrome159` |
| 环境 | Browser/Profile 分层设置语言、设备、屏幕、视口和 Navigator 字段，选择版本化 IDL |
| 数据与消息 | URL、Blob/File、编解码、结构化克隆、经典 DedicatedWorker 与消息通道 |
| 样式与存储 | 常用 CSS、块/Flex/Grid 布局、内存 Storage、基础 Canvas 2D 和 SVG 几何 |
| 诊断 | 控制台/文件日志、JSONL、Web API Trace、占位调用统计和显式 Python 覆盖 |

pyv8c 实现了上述功能的特定范围。IDL 中存在的接口可能仍为占位；模块脚本、完整排版绘制、WebGL、ServiceWorker、流式正文和 HTTP/3 等尚未实现。使用前请查阅[功能范围与限制](docs/FEATURES.md)。TLS 预设不会自动改变 User-Agent、IDL 或其他环境设置。

## 文档

- [快速上手与 Python API](docs/USAGE.md)：安装、生命周期、脚本、导航、请求、异步与取消。
- [环境与接口配置](docs/ENVIRONMENT.md)：IDL 版本、环境覆盖、未实现成员及诊断。
- [网络配置](docs/NETWORK.md)与 [TLS 配置](docs/NETWORK-TLS-PRESETS.md)：代理、超时、继承规则和 JSON 预设。
- [运行日志](docs/LOGGING.md)与 [Web API Trace](docs/TRACE.md)：日志输出、过滤与离线分析。
- [完整文档索引](docs/README.md)。

开发入口为 [AGENTS.md](AGENTS.md) 和 [开发文档](docs/development/README.md)。架构边界、构建与验收资料集中在 `docs/development/`。
