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
