# DataDome / Neiman Marcus

```powershell
..\.venv\Scripts\python.exe -X utf8 -B examples/datadome/neimanmarcus.py
```

在仓库根目录运行，默认代理 `http://127.0.0.1:6696`、等待预算 60 秒。支持 `--proxy none`、`--timeout`。

1. 打开首页，加载当前 interstitial SDK。
2. 在提交边界取得 SDK 当次生成的原始请求，检查必需参数，打印完整 `payload`、`plv3`。
3. 由宿主原样提交这次 Interstitial 请求一次，要求 HTTP 200，读取响应 `cookie` 字段中的非空 `datadome` 值并打印。
4. 拿到三个参数后立即结束，不写入返回的 Cookie，不再携带它访问首页，不做页面正文或放行验收。

`await run(proxy=..., timeout=...)` 返回 `payload`、`plv3`、`datadome`、`elapsed`。CLI 成功时只打印三个参数的完整原值：

```text
payload: …
plv3: …
datadome: …
```

`datadome` 仅含 Cookie 的值，不含 `datadome=` 前缀或 Domain、Path、Max-Age 等属性。`view=captcha` 或其他 `view` 不再作为失败条件：这里只交付参数，不表示站点已放行，也不跟随响应中的验证码 URL。

成功取得三个非空参数时退出码为 0。缺失参数、无挑战可生成参数、HTTP 错误或响应缺少有效 `datadome` 时返回 1。保留总流程超时，不保存 HTML、SDK、参数或日志文件。

## norauto.fr DataDome 滑块案例（2026-12-21）

### 关键要点

- 现象：`https://www.norauto.fr/` 首页 403 interstitial → 提交 interstitial → 首页 403 captcha → `/captcha/check` 返回 200 并下发 `datadome` Cookie → 携 Cookie 重载首页仍返回 403 captcha。
- 同一出口 IP 下，用户本机真实 Chrome 手动拖动滑块可通过；pyv8c 在同一 DataDome 流程下被拒，问题在浏览器请求/环境语义而非出口 IP 本身。
- 对照用户真实 Chrome HAR 与 pyv8c live 抓包，确认 Cookie 传递、`Sec-Fetch-User`、激活状态、check 与重载时序均正常，排除这些原因。
- 用真实 Chrome 与本地离线 fixture 做同条件信号对照，区分了真正差异与调试器污染：
  - 真实 Chrome 在 `Accept-CH` 请求后补发 `sec-ch-device-memory`、`sec-ch-ua-form-factors`，pyv8c 之前缺失。
  - `Sec-Fetch-Storage-Access` 在真实 Chrome 中只随跨站且 credentials 包含 Cookie 的请求发送；pyv8c 之前在第三方 iframe 内的同源 check 请求上也会发送 `active`。
  - loopback（`localhost` / `127.0.0.1`）按安全上下文处理 `Secure` Cookie 的读写，`document.cookie` 行为才与真实 Chrome 一致。
  - `console` 对 `Error.stack` / `Error.prepareStackTrace` 的物化只在 Chrome 附着 DevTools/CDP 时出现；无调试器正常 Chrome 与 pyv8c 一致，因此没有修改 console 实现，避免按被污染的基线引入偏差。
- live 探针确认修复后：interstitial 200 → captcha 200 → 拖动提交 → `/captcha/check` 200 且 Cookie 被首页接受 → 首页 HTTP 200；流程返回 `RESULT 3 200 20.86s`。首次拖动偶发未触发提交，流程重试后提交成功，这是交互时序问题，不影响最终放行。

### 修复内容

- `pyv8c/pyv8c/platform/resources/request_headers.py`
  - 实现 `Accept-CH` 中的 `sec-ch-device-memory` 与 `sec-ch-ua-form-factors` 高熵 Client Hints，并按 Chrome 请求头顺序排布。
  - 按「跨站或第三方上下文 + 跨源请求 + credentials 包含凭据」条件生成 `Sec-Fetch-Storage-Access`，同源请求与默认 `fetch` 不再误发。
- `pyv8c/pyv8c/platform/resources/session.py`
  - 将资源请求的 `credentials` 传入 `browser_headers`，用于上述判断。
- `pyv8c/pyv8c/network/cookies.py`
  - `_for_url` 将 loopback 源视为安全上下文，允许读取在本地 HTTP 页面写入的 `Secure` Cookie。
- 测试
  - `pyv8c/tests/unit/test_request_headers.py`：新增 Storage-Access 触发条件与高熵 Client Hints 回归用例。
  - `pyv8c/tests/browser/test_document_cookie.py`：同步 loopback `Secure` Cookie 的 Chrome 语义期望。

### 验证记录

- 本地离线 45c1 构建拖动信号对照：pyv8c 与无调试器真实 Chrome 布尔类环境信号全部一致。
- 相关回归：`pyv8c/tests/unit/test_request_headers.py`、`pyv8c/tests/browser/test_worker_request_headers.py`、`pyv8c/tests/browser/test_document_cookie.py`、`pyv8c/tests/browser/test_native_console.py`、`pyv8c/tests/unit/test_environment_schema.py`、`pyv8c/tests/browser/test_environment_answers.py`、`pyv8c/tests/integration/test_request_headers_on_the_wire.py`、`pyv8c/tests/browser/test_datadome_parity_regressions.py`，共 66 passed。
- 已知遗留：`pyv8c/tests/integration/test_framework_review_regressions.py::test_page_fetch_enforces_same_site_cookies_on_real_http` 在当前工作区基线上即失败，回退本轮改动后同样复现，不属于本次修复范围。
- 线上验证只记录状态、跳转与脱敏摘要，不保存 Cookie、Token、完整挑战参数或明文遥测。
