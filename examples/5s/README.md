# SteamDB 登录页案例

已于 2026-11-18 在本机通过真实线上验证。交付入口为本目录的 `5s.py`，依赖本项目 pyv8c，不依赖 Chrome、Camoufox、Playwright、HAR 或 cfsolve。

## 运行

在 `G:\pyv8env\pyv8c` 下执行：

```powershell
G:\pyv8env\.venv\Scripts\python.exe -X utf8 -B examples/5s/5s.py --proxy http://127.0.0.1:6696 --timeout 120
```

每次创建新 profile，由框架下载并执行线上原始脚本，通过框架鼠标接口点击验证，再由原始 SDK 继续请求和导航。成功返回退出码 0，失败返回 1。日志不打印 Cookie 或挑战参数，不保存浏览器产物。

`run(proxy=..., timeout=...)` 返回值的 `html` 字段为本次线上响应的真实正文，保存在内存中；其他字段包括 `status`、`method`、`url`、`html_bytes`、`html_sha256`、`document` 和 `elapsed`。

成功时 CLI 输出请求方法和最终 URL、HTTP 状态，并以“页面标题：…；正文 … bytes；Content-Type=…”一行结束。后续正文检查明细、登录控件、正文段落、哈希及统计不打印；这些数据仍可从 `run()` 返回值读取。Cookie 和挑战参数保持不打印。

新增输出后，2026-11-18 20:51:27 再次以新 profile 线上通过：POST 200、35,681 字节、六项检查通过，点击 1 次，耗时 19.36 秒，退出码 0。日志已打印实际响应中的账户公开信息、Cookie 说明及 Steam 跳转和密码说明三个段落；本次 SHA-256 为 `eedd9e288d40609fca315375d373dd3ccfb001cb14f31b2527982c5850f84d48`。输出改动的 13 项验收回归通过。

## 本机验收

正式入口在北京时间 20:16:15 收到：

- POST `https://steamdb.info/login/`，HTTP 200。
- HTML 35,681 字节，标题 `Sign In · SteamDB`。
- `Sign in through Steam` 控件与六项正文检查全部符合截图。
- 新 profile，点击 1 次，耗时约 29.74 秒，进程退出码 0。
- 正文 SHA-256：`32b3c4277b8f4e2240e9a197193425dfd119c1db2f4e89a92de4c28f0f27f1de`。

最终原生扩展重建后，在 20:22:23 再次使用正式入口和新 profile 独立通过：POST 200、35,681 字节、同一标题及全部正文检查通过，点击 1 次，耗时 21.07 秒，退出码 0。第二次 SHA-256 为 `02a848e8793394fb59993ecc76f8f2a9562ebed60bda3d80416a4bb48b11d398`。

最终针对性回归 125 项通过；项目 `tools/check_policy.py` 的 6/6 门禁全部通过。现有 WebSocket 测试发出弃用提示，未出现测试失败。

页面包含动态值，后续哈希可以不同。验收要求当前顶层 GET/POST 文档导航返回目标地址、HTTP 200、HTML 内容类型及登录页正文；单独取得 clearance 不算成功。

## 框架配置和修复

历史验证时本例使用 `Browser(gpu_enabled=False)`。此通用选项使页面、iframe 和 Worker 的 WebGL/WebGPU 上下文与 WebGPU adapter 请求一致返回不可用，保留 CPU Canvas 2D（当前 `5s.py` 已由用户改为 `gpu_enabled=True, webgl_backend='angle'`，见下节复测）。此前模拟 GPU 的部分参数与实际功能不一致。本次先用分析实验验证不可用配置，再正式接入框架并重新运行交付入口，没有向请求填入浏览器捕获的 GPU 回答。

框架同时修复了流转发、OPFS 与 Worker 同步文件访问、COOP/COEP 隔离状态、内存统计快照、CSP/Trusted Types 执行、原生控制台后端、权限及来源策略、输入框长度缺省值、只读计算样式映射和基础 SVG 文字测量。原生扩展已使用现有 V8 15.4.68 在本机重建；迁移机器时需按项目构建说明重建原生扩展。

这些是针对性的兼容实现，不表示全部 Web API 已达到完整 Chromium 一致性。离线测试和线上结果分别验收。

## 对比之前为什么能通过

最后验证到的关键切换是统一关闭 GPU 上下文与 adapter：前面的通用 API 修复已叠加时，默认模拟 GPU 配置仍出现 `600010`；改为 GPU 不可用后，分析实验首次取得目标 POST 200，随后正式入口使用同一通用配置在两个新 profile 中独立通过。原实现的 WebGPU adapter 缺少后续设备能力，模拟 WebGL 的渲染与暴露参数也存在差异。服务端没有公开具体拒绝字段，因此这能证明该切换在当前修复组合中的效果，不能证明 GPU 是全部失败的唯一原因，也不能证明其他每项修复都分别必需。

| 改动 | 修复前 | 修复后与证据 |
| --- | --- | --- |
| GPU 能力一致性 | 暴露模拟 GPU 参数和不完整 adapter | 页面、iframe、Worker 一致返回 GPU 不可用；分析实验及两次正式入口线上通过 |
| CSP / Trusted Types | 受策略约束的字符串赋值与 eval 未执行相应限制 | 相同脚本的三个检查位从 0 变为 Chrome 的 7，相关状态一致 |
| 原生控制台 | 缺少浏览器使用的控制台后端，部分格式转换和计数未执行 | 使用 V8 原生控制台后端；探测调用结果数组从 62 项补到 90 项，内容与 Chrome 一致 |
| OPFS 与 Worker | 文件系统未实现；Worker 同步访问接口曝光缺失 | 实际目录、文件、写入、提交及同步访问；存储探测不再报实现错误 |
| ReadableStream.pipeTo | 接收者检查和流转发语义有差异 | 修复锁、背压、完成及错误传播；对应原生方法检查一致 |
| 隔离、计时和内存 | 忽略 COOP/COEP，内存字段逐次读取实时值 | 隔离状态、SharedArrayBuffer、计时精度按上下文决定；内存使用缓存快照 |
| 来源和权限策略 | 跨域 iframe 仍携带来源；响应头禁用的部分权限返回 prompt | 遵守 same-origin 来源策略及明确的权限禁用；请求头与文档来源回归通过 |
| SVG / 样式 / 输入框 | 文字测量缺失、计算样式映射缺失、输入长度默认值不正确 | 用本机字体整形测量 SVG 文字，补齐映射与缺省值；基础用例通过 Chrome 对照 |
| 成功判定 | 曾仅凭 clearance 判定；此前还遗漏了 POST 成功文档 | 必须取得真实顶层 GET/POST 登录文档的 HTTP 200 与六项正文；这是验收修复，本身不等于求解修复 |

## 分析边界

用户更新的 `steamdb.info.har` 共 31 条请求，记录普通浏览器通过 POST 登录文档取得目标页面，用作成功链对照。MCP 采集、Chrome 同字节离线执行和 cfsolve 源码阅读仅用于分析。私有分析材料位于工作区 `artifacts/steamdb-analysis-20261118/`，未进入程序运行路径。

正式入口不导入参考项目，不读取 HAR，不加载保存的 Cookie、token、探测回答或登录 HTML，不调用自动化浏览器。最终结果来自本框架当次线上请求。

## 2026-12-20 当前状态与最新根因

当前 `5s.py` 使用 `gpu_enabled=True, webgl_backend='angle'`，`run()` 返回 `elapsed`、`status`、`method`、`url`；成功判据为最后一次顶层导航 POST 状态不是 403。旧文中的 `gpu_enabled=False` 与 `html` 返回值属于此前版本的历史记录。

同日用新 profile、同一代理重新线上验收：

- `https://steamdb.info/login/`：顶层导航 `POST /login/` HTTP 200，页面 title 变为 `Sign In · SteamDB`，耗时约 6.6 秒。
- 当前 `5s.py` 的 WIP 默认站点 `https://simple.ripley.com.pe/`：顶层导航 POST HTTP 200，title 变为 `Ripley.com | Tienda online con las mejores ofertas`，退出码 0，耗时约 6.0 秒。

### 问题出在哪个具体点

Turnstile 在挑战流程中会执行一组环境自检探针：同一个 iframe 会话内共 140 项结果，按当次随机顺序组成一个数组，数组里包含 96 个随机会话 token（`_<24 hex>`）、固定字符串结果和 `1` / `0` / `-1` 三态结果。三态语义可理解为通过 / 不满足 / 异常或不合预期。修复前，在**同一份已捕获的 Turnstile iframe fixture** 下重放 Chrome 与 pyv8c：

- 两边探针的随机顺序和全部 token 完全一致，说明脚本版本、随机数序列、会话输入已对齐；
- 140 项中只有 2 项不同：pyv8c 固定有 1 项由 Chrome 的 `1` 变成 `0`，另 1 项由 Chrome 的 `1` 变成 `-1`；
- Chrome 的分布为 20 个 `1`、7 个 `-1`、2 个 `0`，pyv8c 为 18 个 `1`、8 个 `-1`、3 个 `0`；
- 两项差异随 fixture 的随机探针顺序改变位置（例如旧 fixture 在索引 84/90，新 fixture 在索引 48/97 或 84/105），但差异数量始终是两个，属于确定性语义差异，不是偶发超时或调度噪声。

通过把每个元素的 `push` 记录与探针调用轨迹对齐，两项差异最终分别落到下面两个点：

1. **`MutationObserver` 探针（Chrome `1` → pyv8c `0`）**
   - 探针在 `document.createElement('div')` 等脱离文档的节点树上调用：
     `observer.observe(target, {subtree: true, attributeOldValue: true, characterDataOldValue: true, childList: true})`，
     然后依次触发 `setAttribute`、文本 `appendData`、`appendChild` 移动节点，再调用两次 `takeRecords()`。
   - Chrome 首次 `takeRecords()` 返回 4 条记录：带旧值的 `attributes`、带旧值的 `characterData`、以及一条 `childList` 移除记录和一条 `childList` 插入记录；第二次返回空数组。
   - pyv8c 原实现只返回 2 条 `childList` 记录：`attributes` 和 `characterData` 记录都丢了。因为 `observe()` 只在显式 `attributes: true` / `characterData: true` 时才记录，没有按 DOM 规范根据 `attributeOldValue` / `characterDataOldValue` / `attributeFilter` 推断启用对应类型。
   - 另有一个简单探针暴露了第二处不一致：`observe(target, {attributes: true})` 没有要求旧值，pyv8c 的 `MutationRecord.oldValue` 却返回了旧值字符串，而 Chrome 在未请求 `attributeOldValue` 时返回 `null`。
   - 代码层面还有几个同源缺陷：`record_mutation()` 找到第一个观测就 `break`，同一 observer 多目标观测时会漏记；`attributeFilter` 未做过滤；`subtree` 之外的匹配与选项校验、重复 `observe` 替换语义、非 Node 目标与非法选项组合的 `TypeError` 都与 Chrome 不一致。

2. **非法 CSS 选择器探针（Chrome `1` → pyv8c `-1`）**
   - 探针调用 `element.matches('[')` 并检查抛出的错误对象。
   - Chrome 抛的是 `DOMException`：`name === 'SyntaxError'`、`code === 12`、`instanceof DOMException === true`，消息为
     `Failed to execute 'matches' on 'Element': '[' is not a valid selector.`。
   - pyv8c 原实现抛的是 JS 原生 `SyntaxError`（`instanceof DOMException === false`、`code === undefined`），探针因此判为异常并记录 `-1`。
   - 同类问题还存在于 `Element.querySelector` / `querySelectorAll` / `closest`、`Document`/`DocumentFragment` 的查询方法、`insertAdjacentElement` / `insertAdjacentText` / `insertAdjacentHTML` 的非法位置参数，以及 `DOMMatrix` 解析、`WebSocket` URL/子协议校验、`XMLHttpRequest.open` 方法/URL 校验、`Window.postMessage` 非法 `targetOrigin`：这些 Web API 在 Chrome 里按规范抛 `DOMException`（`SyntaxError` 12 或对应的 `SecurityError`），pyv8c 之前抛 JS `SyntaxError` 或消息缺少调用前缀。

### 差异点是怎么定位出来的（排查方案与方法论）

这次排查没有从猜测单个 API 开始，而是先把“Chrome 能过、pyv8c 不能过”拆成可复现、可比较、逐步收敛的证据链。方法可以复用：

1. **固定同一份真实挑战脚本（单变量对照）**
   - 用真实 Chrome headful 在代理下打开挑战页，捕获 `/turnstile/f/` 的 iframe HTML 与响应头（`capture_iframe.py`，仅作诊断）。
   - 本地回放时 Chrome 和 pyv8c 都使用同一份 HTML、同一响应头，只把运行路径中不同会话的 widgetId 做一致替换。
   - 这样脚本版本、混淆函数随机名、探针随机顺序、随机 token 全部固定，差异只可能来自浏览器实现。fixture 有时效，失效时会返回 `code: 110600`/`400`，此时重新捕获，不拿过期样本做结论。

2. **抓取“加密前的遥测”再比较**
   - 通过注入 DOM API hook（`light_hook10det3.js`，确定性 `Math.random`/`crypto.getRandomValues` 并记录日志），在挑战脚本把明文序列化进内存快照时，导出 snapshot 的二进制 `arrs` buffer。
   - 140 项结果数组以 `u16 count=140` 的 dyn 数组编码出现在快照中；用 `8c 00` 扫描并手工解码得到数组（绕开解码器对大记录失败的 bug），保存 CH/PY 两份数组逐项比对。
   - 先确认随机顺序和 token 相同、差异数量固定，再把所有环境差异收敛到这 2 项。

3. **排除假差异，避免被噪声带偏**
   - 对比了 13 项 Web API 元数据 inventory 差异（`attributionSrc`、`browsingTopics`、`Performance.measureUserAgentSpecificMemory`、`WebTransport` 方法等），在 PY 回放时运行时对齐后 140 数组差异不变，排除其为本轮原因。
   - 还排除了 hook 注入方式造成的假差异：将 hook 作为新增 `<script>` 插入会拆分相邻文本节点，导致 `HEAD.childNodes` 数量不同；改为把 hook 拼接进原挑战内联 `<script>` 开头（`INLINE_HOOK=1`，去掉 `document.currentScript.remove()` 的 `light_hook_inline.js`）后，文本节点差异消失，140 数组的两个真实差异仍在。
   - 对外部 API 统计/日志的不对称（hook 包装差异、异步任务交错）不作为根因，只认同一 fixture、同一脚本、同一顺序下可复现的返回值/异常差异。

4. **对混淆脚本做 AST 解混淆与动态轨迹**
   - 用 acorn 解析挑战内联脚本，自动定位 `atob + globalThis` 的字符串解码器（每次捕获名字随机，如 `a0`/`b0`/`ab`），把全部解码调用替换为字符串常量并美化输出，得到可读脚本，用于定位 `getPrototypeOf`/`getOwnPropertyNames`/`Object.create` 等逻辑。
   - 但挑战主体逻辑在 JSVMP/平坦化 VM 中，静态看不够。进一步按结构特征动态插桩 VM 辅助函数：13 参数且最后一个参数带默认值的是 VM 操作分发函数（不同 fixture 名字随机，如 `Dn` / `wk` / `uv`），11 参数的是调用处理器（如 `BH` / `GI` / `M6`）；包装它们记录每次调用的 receiver、函数名、参数摘要、返回值/异常，输出完整调用轨迹（CH 约 1.8 万条、PY 约 1.6–1.8 万条）。
   - 在包装器里维护一个最近调用环（ring），并在 `Array.prototype.push` 被调用时把刚 push 的值和最近调用环一起记下；这样能把 140 数组中的每个值精确回连到产生它的探针调用序列（`createElement`、`setAttribute`、`observe`、`takeRecords`、`matches` 等），而不必猜索引含义。

5. **按调用环对齐 CH/PY，定位到两个探针**
   - 两边探针的 push 结果序列一致，只有两处值不同：
     - 带 `createElement/setAttribute/observe/setAttribute/takeRecords/disconnect` 调用环的探针：CH 结果 `1`，PY `0`；随后用额外日志记录 `MutationObserver` 的实际记录数组，确认 CH 4 条、PY 2 条（缺 attributes/characterData），且未请求旧值时 PY 旧值不为 null。
     - 带 `createElement/matches` 的探针：CH 结果 `1`，PY `-1`；在 hook 中捕获 `matches` 抛错对象，确认 CH 为 `DOMException`（`SyntaxError`，code 12），PY 为 JS `SyntaxError`（`DOMException` 实例判断为 false、code 为 undefined）。

6. **用 Chrome 做最小语义判定，再落到浏览器层修复**
   - 对每个疑点直接在真实 Chrome 里执行最小片段核对：异常构造器/`instanceof DOMException`/`name`/`code`/完整消息；`MutationObserver` 的选项组合校验（空选项、`attributes:false + attributeOldValue:true`、`attributes:false + attributeFilter`、`characterData:false + characterDataOldValue:true`、`attributeOldValue:false` 隐含启用、`attributeFilter` 大小写敏感、同值 `setAttribute` 也产生记录、重复 `observe` 覆盖旧观测等）。
   - 然后在 pyv8c 离线页面用同一段最小脚本对照，修改负责该语义的模块，不再复用诊断用的临时 hook 或伪造返回值。

### 具体修改内容

1. `pyv8c/pyv8c/web/dom/mutation.py`（重写 `MutationObserver` 相关逻辑）
   - `fn_observe`：
     - 校验目标必须是 `Node`，否则抛 `Failed to execute 'observe' on 'MutationObserver': parameter 1 is not of type 'Node'.`；
     - 按 WebIDL 字典顺序读取 `attributeFilter`、`attributeOldValue`、`attributes`、`characterData`、`characterDataOldValue`、`childList`、`subtree`；
     - 规格推断：`attributeOldValue` 或 `attributeFilter` 存在时 `attributes` 设为 true，`characterDataOldValue` 存在时 `characterData` 设为 true；
     - 校验非法组合并产生与 Chrome 一致的 `TypeError` 消息（仅当显式 `attributes:false` 时设置 `attributeOldValue:true`/`attributeFilter`；显式 `characterData:false` 时设置 `characterDataOldValue:true`；三项全 false 时提示至少设置一个）；
     - `attributeFilter` 转成字符串集合并用于精确匹配（保持大小写敏感）；
     - 同一 observer 重复观察同一 target 时替换旧观测，而不是追加。
   - 记录匹配：`_interested()` 遍历该 observer 的所有观测，按 `subtree`、类型开关、`attributeFilter` 判断；只有观测 `attributeOldValue` / `characterDataOldValue` 为 true 时才携带 `old_value`，否则为 `null`；修正原先匹配第一个就 `break` 导致漏记的问题。
   - `_record` / `_deliver` / `takeRecords`：记录入队并保持微任务通知；`takeRecords()` 取走并清空队列；`disconnect()` 清空观测和队列。
   - 记录内容保持 `addedNodes` / `removedNodes` 为 `NodeList`，`previousSibling` / `nextSibling` / `attributeName` / `oldValue` 空值为 `null`。

2. `pyv8c/pyv8c/web/css/selectors.py`
   - 保留内部 CSS 解析抛 `PageSyntaxError`（CSSOM/内部调用方如 `cascade.py`、host `page.query_selector` 仍按原契约捕获）。
   - 新增 `selector_error(operation, interface, selector)`，生成 `DOMException("SyntaxError", "Failed to execute '<op>' on '<iface>': '<selector>' is not a valid selector.")`。
   - 新增 `parse_for_page`、`matches_for_page`、`select_for_page` 三个边界包装，把内部 `PageSyntaxError` 转成上述 `DOMException`。

3. `pyv8c/pyv8c/web/dom/element.py`、`document.py`、`nodes.py`
   - `Element.fn_querySelector` / `fn_querySelectorAll` / `fn_matches` / `fn_webkitMatchesSelector` / `fn_closest`、`Document.fn_querySelector` / `fn_querySelectorAll`、`DocumentFragment`（含 `ShadowRoot`）的查询方法全部改走 `select_for_page` / `matches_for_page` / `parse_for_page`，消息中的接口名使用 `Element`、`Document`、`DocumentFragment`（ShadowRoot 在 Chrome 中也是 `DocumentFragment`），操作名区分 `matches`、`webkitMatchesSelector`、`querySelector`、`querySelectorAll`、`closest`。
   - 删除因此不再被引用的 `Document.query_selector`、`query_selector_all`、`matches` 内部包装。
   - `Element._adjacent_position` 统一校验 `insertAdjacentElement` / `insertAdjacentText` / `insertAdjacentHTML` 的位置参数，非法时抛 `DOMException("SyntaxError", ...)`，消息保留原始输入大小写并列出 `'beforeBegin', 'afterBegin', 'beforeEnd', or 'afterEnd'`（与 Chrome 一致）。

4. `pyv8c/pyv8c/web/dom/matrix.py`、`websocket.py`、`fetch/xhr.py`、`bom/window.py`
   - `DOMMatrix` 构造解析失败和 `setMatrixValue` 解析失败改为 `DOMException("SyntaxError", ...)`。
   - `new WebSocket` 的非法 URL、重复/非法子协议，以及 `close()` 原因超过 123 UTF-8 字节，改为 `DOMException("SyntaxError", ...)` 并按 Chrome 给出具体 URL/子协议/close 前缀消息。
   - `XMLHttpRequest.open` 的非法 HTTP 方法改为 `DOMException("SyntaxError", ...)`，禁止方法改为 `DOMException("SecurityError", "'METHOD' HTTP method is unsupported.")`，URL 解析失败（含 `urljoin`/端口解析异常）改为 `DOMException("SyntaxError", "... Invalid URL")`。
   - `Window.postMessage` 非法 `targetOrigin` 改为 `DOMException("SyntaxError", ...)` 带原始 origin 的消息。

5. 测试
   - 新增 `pyv8c/tests/browser/test_dom_members.py::test_mutation_observer_infers_old_value_options_and_keeps_requested_values` 与 `test_mutation_observer_observe_validation_matches_the_dictionary_rules`，覆盖选项推断、旧值开关、`attributeFilter`、`subtree`、记录类型/数量/旧值和非法选项消息。
   - 新增 `pyv8c/tests/browser/test_element.py::test_selector_syntax_errors_are_dom_exceptions`，覆盖 Element/Document/DocumentFragment/ShadowRoot 查询方法、`closest`、`insertAdjacent*` 的 `DOMException` 类型、name、code 和消息。
   - 新增 `pyv8c/tests/browser/test_api_arguments.py::test_web_api_syntax_errors_are_dom_exceptions`，覆盖 DOMMatrix、WebSocket、XMLHttpRequest.open、postMessage。
   - 更新 `pyv8c/tests/browser/test_stylesheet_selector_cache.py` 的旧期望：非法选择器错误从 `error instanceof SyntaxError` 改为 `error instanceof DOMException && error.name === 'SyntaxError'`（与 Chrome 一致）。

### 验证结果与边界

- 同一份新捕获的 Turnstile iframe fixture 重放：Chrome 与 pyv8c 的 140 项探针数组 **完全一致，0 差异**（20×`1`、7×`-1`、2×`0`、`117`、`13` 和全部字符串/token 相同）。
- SteamDB 线上：`POST https://steamdb.info/login/` HTTP 200，title 为 `Sign In · SteamDB`，约 6.6 秒。
- 当前 WIP 的 ripley 站点：正式命令退出码 0，顶层 POST HTTP 200，title 为 `Ripley.com | Tienda online con las mejores ofertas`，约 6.0 秒。
- 相关浏览器回归与单元测试通过（该组测试 244 项通过，另有 3 项既有失败与本次无关：WebGL `getError` 1281、DOMMatrix 旋转浮点 ULP 期望、本机字体网络错误）。`tools/check_policy.py` 的 3 个门禁失败来自工作区已有未提交改动（`cascade.py` 引 `dom.layout` 等分层/原生 include 布局问题），不是本次修复引入。
- 这些是 Turnstile 环境探针差异的已定位修复，不表示全部 Web API 或所有站点均无其他差异；外部成功与局部数组一致分开验证。诊断脚本、捕获的 fixture 和轨迹仅用于分析，不入库，正式入口不读取它们。

## 2026-12-24 NodeSeek 案例：`performance.memory` 量化导致 600010

### 主要问题

NodeSeek 的 Turnstile 复选框点击后，widget 一直进入 error-callback（登录接口返回的错误码 `600010`），取不到 Token；同环境真实 Chrome 159 可以通过。

根因是 pyv8c 的 `performance.memory` 语义与 Chrome 不一致：

- `pyv8c/pyv8c/foundation/heap_memory.py` 的 `HeapMemoryCache` 把堆值量化到 100 个桶（最大桶 `3,760,000,000`），并且非跨源隔离页面的缓存间隔写成 1200 秒，导致同一页面的 `usedJSHeapSize` / `totalJSHeapSize` / `jsHeapSizeLimit` 长期静止且上限偏小。
- Chrome 159 实测（跨源隔离与非隔离页面一致）：返回 V8 原始精确字节值、约 50ms 刷新一次、同一执行线程共享缓存、每次读取仍返回新的 `MemoryInfo` 对象；本机 V8 原始 `jsHeapSizeLimit` 为 `4,395,630,592`，pyv8c 的 V8 原始值本来也是这个数，只是被 `HeapMemoryCache` 截断了。
- CF 挑战脚本的 241B 环境探针会读取 6 次 `performance.memory`，并把每组 `[used, total, limit]` 用 **`Number.prototype.toString(29)`** 编码后上报。修复前 pyv8c 上报的 `limit` 是量化后的 `3,760,000,000`（base29 `6993p0c`），Chrome 是 `4,395,630,592`（base29 `7b8o19k`），挑战因此失败。

修复：

- `foundation/heap_memory.py` 删除量化桶，固定 50ms 刷新并始终返回原始 `used` / `total` / `limit`（保留 `external` 累加和副本语义）。
- `platform/services.py` 两处 `memory_snapshot` 去掉不再需要的 `precise` 参数。
- `examples/5s/5s_tunsite.py` 同时修复验收脚本自身问题：原固定用户名 `pyv8c-invalid-check@example.com` 长 31 字符，超过站点 30 字符上限，服务端先返回 HTTP 422 参数校验错误；缩短为合法长度后，登录接口返回 HTTP 400 业务错误“用户名/邮箱或密码错误”。`_login_probe_passed()` 改为允许 4xx JSON 业务错误通过，同时仍拒绝验证码错误提示、非 JSON、`success` 非 `false`、缺少错误信息和 5xx。

验证：纯 pyv8c Turnstile fixture 连续 4 次取得长度 816 的 Token；真实 NodeSeek 示例使用正式环境直接验收通过（耗时约 16.8 秒，退出码 0）。相关单元/浏览器回归 73 项通过。

### 这次为什么耗时久，最后是怎么定位到的

这次真正的难点不是触发失败，而是如何从混淆脚本和大量随机化遥测中找出 **哪个环境值** 被检测。前期已经对齐了 140 项探针数组、MutationObserver、CSS 选择器等差异，但 `600010` 仍在，说明还有独立差异。最终定位依靠的是“对编码原语挂钩 + 同类 Chrome 语义实验”，而不是硬解加密遥测：

1. **先固定同一份挑战 HTML fixture**：Chrome 与 pyv8c 使用同一脚本、同一随机序列和会话输入，确认差异可稳定复现，并按事件大小/类型聚类比较。大部分差异是随机会话值或排序，不应直接归因。
2. **一开始按 base36 解码思路检查 241B 事件，走了弯路**：该事件里的编码串长度固定、数值形态相似，但按 base36 无法对应到 Chrome 的堆值，因此被误当成引擎常量 hash。
3. **改对 `encoding primitive` 挂钩后突破**：在隔离 fixture 的诊断脚本里 hook `Number.prototype.toString`、`BigInt.prototype.toString`、`Array.prototype.join`，记录调用时的基数、原始数值和输出。捕获到 `radix=29` 与 `157000000`、`91700000`、`3760000000` → `6993p0c` 等记录；再拿 Chrome 同探针的 `4,395,630,592` → `7b8o19k` 对照，立刻锁定 `performance.memory` 的三个字段。
4. **用 Chrome 做最小语义对照**：分别测普通页面和 COI 页面、测量连续读取的刷新间隔（约 50ms）、确认每次访问返回新对象、确认原始 `jsHeapSizeLimit`；同时确认 V8 原生堆统计本来正确，问题只在 `HeapMemoryCache` 的量化与 1200 秒缓存。
5. **用最小内存补丁先证明、再落库**：不改仓库代码，只在内存中 monkeypatch `HeapMemoryCache.snapshot` 为“50ms + 原始值”，同一 fixture 和真实站点立即拿到 Token；证明这就是必要且充分的根因修复后，再修改 `heap_memory.py` 与 `services.py`，最后用正式代码复测。

### 下次改版可复用的快速定位清单

1. **固定 fixture，先做可复现的 A/B**：同一份挑战 HTML/响应头、同一脚本版本，Chrome 通过、pyv8c 失败；fixture 过期（如 `110600`/`400`）时重新捕获，不拿过期样本下结论。
2. **先比较事件序列，不急着逆加密**：按大小/事件类型分组，比较公共事件的规范化 multiset，区分固定值、随机值、顺序差异；随机差异先排除。
3. **遇到固定长度编码串，优先 hook 编码原语**：`Number/BigInt.prototype.toString(radix)`、`Array.prototype.join`、`JSON.stringify`、`TextEncoder`、`btoa`/`atob`、`crypto` 等，记录 `(radix, 输入, 输出)`，从已知输出反查输入。不要先假设 radix 是 36 或 16，直接看实际参数。
4. **把“事件值”回连到产生它的探针调用**：维护最近调用环（如 `createElement → setAttribute → observe → takeRecords`），在 `Array.prototype.push` 时记录值和调用环，就能把数组索引差异落到具体 Web API，而不是猜索引含义。
5. **对每个候选差异做 Chrome 单变量实验**：分别在普通/COI/不同视口等条件下验证真实语义；也可以做负向注入实验——把差异注入能通过的 Chrome，若不致败，说明 CF 容忍该差异，不应继续投入。
6. **先用最小 monkeypatch 验证因果，再改框架**：只改一个函数/常量就能拿到 Token，才说明找到根因；随后按所属层做最小通用修复，复跑离线测试与真实站点。
7. **保留已知检测点清单**：目前 Turnstile 已确认会检查 `performance.memory`（原始值与 50ms 刷新、base29 编码）、`MutationObserver` 记录与选项推断、Web API 异常必须是 `DOMException`（含正确 `name`/`code`/调用前缀消息）、以及 `Navigator.prototype.webdriver` 等属性的原生 `toString` 形态。下一次改版可先按这份清单核对，再进入差异聚类。

诊断 hook 和 fixture 仅用于分析，正式入口不读取它们；本文所有数值均为本机采集，不包含 Cookie、Token 或账号凭据。

## Turnstile 通用模式（5s_tunsite.py）

`5s_tunsite.py` 默认打开 NodeSeek 登录页 `https://www.nodeseek.com/signIn.html`，也可通过 `--url` 指定任意包含 Turnstile 的页面：

```powershell
..\.venv\Scripts\python.exe -X utf8 -B examples/5s/5s_tunsite.py --proxy http://127.0.0.1:7890 --timeout 90
```

流程：

1. 通过 `page.net` 获取目标页面 HTML 并识别 Turnstile sitekey（NodeSeek 默认站点使用其公开 sitekey；其他站点从 HTML 或同源脚本中查找）。
2. 用 `page.set_content` 构造只加载 Cloudflare Turnstile SDK 的最小页面，不执行站点页面 JS；出现可点的复选框时通过框架鼠标接口点击，不出现则等待自动完成。
3. 从页面 DOM（含 shadow/子 frame）的 `input[name="cf-turnstile-response"]` 读取当次 Token，不打印 Token 或 Cookie。
4. 取得 Token 后通过 `page.net.post` 直接向同源 `/api/account/signIn` 发送固定无效凭据与 `x-captcha-token` / `x-captcha-source` 请求头，要求返回业务错误而不是验证码失败；不会使用真实账号。`--no-login` 可只取得 Token，`--expect 文本` 可要求登录错误消息包含指定片段。

`run(url=..., proxy=..., timeout=..., verify_login=..., expect=...)` 返回 `token`、`elapsed`；完成登录验收时还包含 `response`。
