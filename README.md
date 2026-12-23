# pyv8c

> 开发前必读：[AGENTS.md](AGENTS.md) · [架构边界](docs/ARCHITECTURE.md#不能越过的边界) · [开发规范](docs/DEVELOPMENT.md)。已有引擎能力足够时，新增普通 Web API **只改 Rust**。

pyv8c 在 Windows x64 上通过 Python 驱动 V8。Rust 持有绑定计划、浏览器对象和导航状态，C++ 负责 V8 接入。公开 API 提供同步和异步两种调用方式。

```python
from pyv8c.sync_api import Browser

with Browser() as browser:
    page = browser.new_profile().new_page()
    print(page.evaluate("1 + 1"))  # 返回字符串 "2"
```

异步入口为 `pyv8c.async_api.Browser`，使用 `async with` 和 `await page.evaluate(...)`。Browser 可用 `idl_path` 选择 Chromium 145 或 154 的运行包，默认 154；环境设置按 Browser 和 Profile 分层覆盖。网络策略可通过 `Browser(transport=...)` 与 `new_profile(transport=...)` 分层配置，见[网络传输](docs/NETWORK.md)。

遇到 IDL 已暴露但尚未实现的 Web API 时，默认在标准错误流提醒一次，脚本继续执行。普通方法和 getter 返回 `undefined`，setter 忽略写入；Promise 接口兑现为 `undefined`，可构造接口保留空实例。每页按成员和操作去重，调用次数可通过 `profile.web_api_overrides.diagnostics()` 查看。占位值不代表功能可用，例如继续对 `undefined` 取属性仍会触发 JS 的 TypeError。详见[占位行为](docs/IDL.md#未实现成员)。

通过 `Browser(log=LogConfig(console=True))` 在终端查看彩色运行日志。使用 `LogConfig(output="session.txt", console=True)` 可同时写入当前目录。同步和异步模式都直接调用 `browser.logs.info("开始加载 {}", url)`。发布遇到背压时的处理见[日志配置](docs/LOGGING.md)。

可用 `Browser(trace=True)` 开启绑定跟踪，调用 `page.trace_report()` 汇总未实现成员、异常和调用来源，调用 `page.read_trace()` 取走原始事件。需要观测属性存在性、自有描述符或动态属性时，可在建页前选择 `TraceConfig(mode="deep")`。过滤、深度模式限制、文件输出和异步用法见[运行跟踪](docs/TRACE.md)。

## 构建和验收

准备 MSVC x64、CMake、Ninja、LLVM/Clang、Git、Perl、rustup、V8 SDK 15.4.68、Python 3.15 和 3.15t、Maturin 与 uv。仓库通过 [rust-toolchain.toml](rust-toolchain.toml) 固定 Rust 1.100.0。首次构建或更新依赖时先联网准备 Cargo 缓存，之后可跳过第一条命令：

```powershell
python tools/fetch_rust.py
pwsh -File ./build.ps1 -BuildDirectory build/runtime-ninja -Wheel -Python build/visit315/Scripts/python.exe -FreeThreaded build/visit315t/Scripts/python.exe
```

`-V8Root` 默认指向 `build/v8-sdk/versions/15.4.68/v8`。以上命令复用 `build/runtime-ninja`。省略 `-Wheel` 时只构建和验证原生 SDK；带上该参数会在 `build/runtime-ninja/wheels/` 生成一个适用于两种解释器的 wheel，并分别安装验收。构建清单见 `build/runtime-ninja/staging.json`。

与本机 Chrome 对照时使用 build/verification/chrome145/chrome-win64/chrome.exe 和 build/verification/chrome154/chrome-win64/chrome.exe。两份浏览器用于版本匹配的反射与本地行为 fixture 复核，不是构建依赖，详见 [IDL 对照说明](docs/IDL.md)。

## 当前范围

`page.goto()` 支持 `about:blank` 和有限的 HTTP(S) 导航：重定向、Cookie、HTML 解析、内联与外链经典脚本、DOMContentLoaded 和 load。HTML 响应完整缓冲后解析，DOM 按脚本和 iframe 的插入点分段挂载。支持经典脚本阻塞、defer、async、动态插入和 iframe 的初始文档、srcdoc、HTTP(S) 导航及同源访问检查。`goto()` 等到顶层 load 回调结束。支持经典 DedicatedWorker 与 MessageChannel。尚未实现流式解析、module、document.write、完整 DOM 和 SharedWorker。详见[文档加载与子窗口](docs/ARCHITECTURE.md#文档加载与子窗口)。IDL 中可见的成员可能仍为占位。

[样式和布局](docs/ARCHITECTURE.md#样式和布局)支持行内声明、style 元素、同源 HTTP(S) 样式表、常用块布局、Flex、Grid 和二维变换。修改样式、表单状态或树结构后，已有的 getComputedStyle() 对象读取新值；getBoundingClientRect() 返回读取当时的矩形。文本宽度为近似值，尚未实现完整行内排版、字体塑形和绘制。

同一 Profile 下同源页面共享 `localStorage`，`sessionStorage` 随顶层页面隔离，均保存在内存中。支持 Canvas 2D 纯色矩形和 PNG 导出、SVG 点和矩阵运算、基础形状的 `getBBox()`，以及随视口更新的 `matchMedia()` 查询。详见[能力范围与限制](docs/WEB-API-BRIDGE-COVERAGE.md)。

数据对象支持 `URL`、`URLSearchParams`、`Blob`、`File`、文本和 Base64 编解码，以及带 ArrayBuffer 转移的 `structuredClone()`。`Blob.text()`、`arrayBuffer()`、`bytes()` 返回 Promise。同一文档中，Blob URL 支持创建、读取和撤销。

页面可使用 `Headers`、`Request`、`Response`、`fetch()`、异步 `XMLHttpRequest` 和 `AbortController`。它们复用 Profile 的网络和 Cookie，默认由 Rust 执行。每个 Profile 的 TLS、HTTP 版本、连接池、超时和显式代理策略在创建时冻结，见[网络传输](docs/NETWORK.md)。HTTP 响应完整缓冲后才交付，支持文本、JSON、Blob 和二进制读取；暂不支持 Streams、FormData、同步 XHR 和 XML 文档解析。`page.request()` 是宿主接口，不套用脚本发起请求的 CORS 规则。详见[页面网络与取消](docs/ARCHITECTURE.md#页面网络与取消)。

动态 DOM 支持普通节点创建、移动、替换、克隆和跨文档收养。`querySelectorAll()` 返回静态列表，`children`、`childNodes`、`getElementsBy*` 会跟随树和相关属性变化。示例：

```python
from pyv8c.sync_api import Browser

with Browser() as browser:
    page = browser.new_page()
    print(page.evaluate('''
        const section = document.body.appendChild(document.createElement('section'));
        const live = section.children;
        section.append(document.createElement('p'));
        const saved = section.querySelectorAll(':scope > p');
        saved[0].remove();
        [saved.length, live.length].join(',')
    '''))  # 1,0
```

正式代码位于 [src/pyv8c](src/pyv8c/)、[src/rust](src/rust/)、[src/cpp](src/cpp/) 与 [src/abi](src/abi/)。运行资产在 [idls](idls/) 和 [envs](envs/)。

[开发文档索引](docs/README.md) · [架构图](docs/ARCHITECTURE.md) · [开发规范](docs/DEVELOPMENT.md) · [Web API 建设计划](refactoring-plan/PLAN.md)
