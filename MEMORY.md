# 项目记忆

## 长期约束

- 2026-12-12，用户明确环境验证目标：使用实际 demo 发现并改善 pyv8c 的
  浏览器兼容性，单独交付 HAR 静态差异不能完成该目标。

## 已验证问题与解决方法

- 2026-12-17，`examples/5s/5s.py` 以前只在轮询时检查总时限，初始化
  请求挂起时会超过 `--timeout`。现在初始化、导航和页面等待共用
  `asyncio.timeout_at`，关闭和并发收尾在计时范围外执行。离线回归见
  `pyv8c/tests/unit/test_5s_timeout.py`。标题变化仅记日志，未观察到
  导航 POST 的超时不能说明浏览器权限或站点检测发生了变化。

- 2026-12-17，`examples/5s/5s.py` 的“页面已加载”只表示到达
  `DOMContentLoaded`。用 `real_network=False` 和本地资源加载器给
  `run()` 提供普通外链脚本，正常结束、同步抛错、Promise 拒绝和一直
  pending 在没有导航 POST 时均可得到同一超时。页面错误和拒绝经
  `pyv8c/pyv8c/platform/lifecycle.py` 派发，不保证写入 INFO 日志。
  此结论仅说明日志的局限，未判定线上原因。

- 2026-12-17，`examples/5s/5s.py` 的 `run()` 在自建本机 HTTP 页面上与
  Chrome 159.0.8154.59 对照。两者均依次请求 HTML、外链 JS、JSON，
  再通过定时器提交表单，服务器收到相同的 `total=42`。该对照关闭了
  GeoIP，未使用代理或第三方验证服务。相同页面的离线回归见
  `pyv8c/tests/unit/test_5s_timeout.py::test_example_waits_for_script_initiated_form_submission`。

- 2026-12-17，`threaded_pages=True` 时，旧版 `Page._call_async` 通过
  `post()` 投递任务，调用者超时后 V8 仍使用驱动的默认时限，撤销等待也
  不会移除排队的脚本。现经 `foundation/execution_state.py` 的
  `call_async()` 让队列和 V8 共用截止时间，取消只中止对应调用。
  导航取消时先取消加载，再交给页面线程清理，避免调用线程同步阻塞。
  关闭线程化顶层页面时先停止该执行组的后台脚本，再回收页面。
  离线复现及回归见 `pyv8c/tests/integration/test_threaded_page_deadlines.py`。

- 2026-12-12，`examples/datadome/neimanmarcus.py` 的当前流程在宿主提交
  interstitial 并取得参数后结束，不执行后续首页访问。该行为与示例 README
  一致；不能仅凭 HAR 缺少后续导航推断框架导航故障。依据：静态核对代码及
  README，离线记录见 [HAR 流程核对](examples/datadome/har-comparison.md)。

- 2026-12-12，本机 `.venv` 原先缺少 reference extra 的 Playwright，导致
  Chrome 对照测试 39 项全部跳过且 pytest 返回 0；需检查跳过数，不能仅看
  退出码。按 `uv.lock` 导出的 reference 约束安装 Playwright 1.65.2 和
  greenlet 3.5.6 后，对照本机 Chrome 159.0.8154.58 的资源、重定向和执行模型
  三组测试实际通过 39 项；本地资源与导航集成四组通过 102 项。完整命令及
  验证边界见 [本地兼容性验证](examples/datadome/har-comparison.md#本地兼容性验证2026-12-12)。

- 2026-12-17，`examples/5s/5s.py` 停在只加载 `chl_page/v1` 与
  `turnstile/api.js` 有两个叠加根因：一是移除 iframe 时
  `FrameResourceController.discard_iframe_context` 投递 `page._retire` 关闭了
  子 realm 的 V8 context，而 Cloudflare 脚本仍持有移除前保存的
  `contentWindow` 引用，随后访问触发 `V8 context is closed`；Chrome 会停掉被移除
  frame 的定时器/rAF，但保留旧 Window 可读（`document`/`navigator`/`location`）。
  现由 `Page._discard_frame()` 停用子页面活动但保留 realm 至父页面 `_retire`，
  回归见 `pyv8c/tests/integration/test_frame_removal.py` 与 corpus
  `a_removed_frame_keeps_its_saved_window_readable`。
  二是跨源 `Window._cross_origin_member` 直接返回裸 Python 方法，JS 侧名字为
  `fn_postMessage`、length 为 0，Turnstile 的混淆 VM 未将其识别为原生
  `postMessage`，把内部虚拟 Proxy 直接传给 postMessage，V8 按规范抛
  `DataCloneError`（Chrome 同样拒绝 Proxy）。给 `fn_postMessage`/`fn_close`/
  `fn_focus`/`fn_blur` 附加正确 `IdlSpec` 并把跨源查询标志设为
  `ReadOnly|DontEnum` 后修复，回归见 `test_window_security.py`。
  Turnstile 对 `new Date("999-12-01")` / `new Date("12/1/999")` 的 4 位本地日期
  探测在本环境 V8 中与 Chrome 一致，无需改解析器，已由上述 corpus 用例覆盖。
  验证：5s demo 观察到导航 POST HTTP 200（约 9 秒），相关集成/单元/repro 测试通过。

- 2026-12-20，`examples/5s/5s.py` 的 Turnstile 探针 140 项结果数组中仍与 Chrome
  有 2 项差异（`1→0`、`1→-1`），同 fixture 重放确认根因是 `MutationObserver`
  与非法 CSS 选择器的异常类型：
  1. `MutationObserver.observe` 需按字典规则由 `attributeOldValue`/
     `characterDataOldValue`/`attributeFilter` 推断启用 `attributes`/`characterData`，
     校验非法组合，`attributeFilter`/`subtree` 过滤，只在要求时记录 `oldValue`；
     原实现提前 `break` 且总是写旧值。已重写 `pyv8c/web/dom/mutation.py`。
  2. `Element.matches`/`querySelector(All)`/`closest`/`insertAdjacent*`、
     `DOMMatrix`、`WebSocket`、`XMLHttpRequest.open`、`Window.postMessage` 的
     非法参数在 Chrome 抛 `DOMException`（name `SyntaxError`、code 12），原实现
     抛 JS `SyntaxError`。现边界统一 `dom_exception("SyntaxError", ...)`，CSS
     内部解析保留 `PageSyntaxError`；消息按 Chrome 前缀化。
  验证：同新 fixture 重放 CH/PY 140 项数组完全一致（20×1、7×-1、2×0、117、13
  与全部字符串相同）；SteamDB 登录页顶层 POST 200 且 title=`Sign In · SteamDB`，
  当前 WIP 的 ripley 站点 POST 200、退出码 0。回归见 `test_dom_members.py`、
  `test_element.py`、`test_api_arguments.py`；`test_stylesheet_selector_cache.py`
  的旧期望已改为 `DOMException`。

## 技术决策

## 待解决问题

- 2026-12-12，CMA 两份 HAR 的服务端 JSON 流程选择不同，但来自独立会话，
  且没有 JS 执行和生命周期证据，尚未定位通用运行时缺陷。后续兼容性工作
  需要本地合成页面的独立最小复现；不能将服务端 view 差异直接写成框架根因。
