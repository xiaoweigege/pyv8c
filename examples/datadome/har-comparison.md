# CMA HAR 离线流程核对

分析日期：2026-12-12。输入为桌面的 `pyv8c-cma-datadome.har` 和
`chrome-cma-datadome.har`。仅解析本地记录，没有访问站点、重放请求或运行挑战脚本。
本文不保存 Cookie、挑战参数、完整 URL 查询串或请求体。

## 已验证结果

| 观测项 | pyv8c | Chrome |
| --- | --- | --- |
| HAR 导出工具 | Reqable 3.0.35 | Reqable 3.0.35 |
| HAR 条目数（含辅助请求和 CONNECT） | 9 | 15 |
| 首次首页请求时间（UTC） | 2026-12-11 13:48:34.930 | 2026-12-11 14:26:45.977 |
| 首次首页响应 | HTTP 403 | HTTP 403 |
| interstitial 文档响应 | HTTP 200 | HTTP 200 |
| interstitial POST 响应 | HTTP 200 / application/json | HTTP 200 / application/json |
| POST JSON 的 view | captcha | redirect |
| POST JSON 存在非空 cookie 字段 | 是 | 是 |
| POST 后再次访问首页 | 记录中没有 | HTTP 200 |

两份记录都包含初始拒绝、脚本加载、interstitial 文档和 POST 响应。
请求成功返回 HTTP 200 与服务端选择何种后续流程是两回事；两份 POST 均含
cookie 字段也不足以单独证明访问已经放行。Chrome 的记录另外包含后续首页
HTTP 200，但仅凭 HAR 不能确认页面脚本与全部资源执行完成。

## 对当前示例的解释

`neimanmarcus.py` 当前目标为 CMA 网站。代码在拦截器中捕获 POST，向页面返回
本地合成响应，再由宿主提交捕获的请求。获取参数和响应后即返回，不执行后续
首页访问；示例 README 也明确不以 view 判定放行。

因此，pyv8c HAR 缺少后续首页请求与当前示例的停止条件一致，不能据此断言
框架的导航实现出错。磁盘上的当前代码与历史 HAR 对应运行版本是否完全一致
尚未验证。

## 证据局限

- 两次首页请求相隔约 38 分 11 秒，属于两次独立会话；不是仅改变运行引擎的
  受控实验，不能把服务端响应差异唯一归因于框架。
- 两份 HAR 的 pages 均为空，也没有 browser 元数据；无法据此还原完整页面
  生命周期、JavaScript 异常、API 返回值或执行任务顺序。
- Chrome HAR 的两个 CONNECT 条目 status 为 0；pyv8c 的一条图片记录 time
  为 -1、正文大小为 0。这些记录不能单独证明 HTTP 失败、超时或资源加载缺陷，
  需要对应的网络错误和完成事件才能确认。
- 本次没有解码挑战载荷、分析检测脚本或建立环境属性与验证码判定的关联。

## 框架兼容性工作的验收条件

当前证据尚未定位一个可独立复现的通用框架缺陷，所以没有修改运行时或环境档案。
后续通用兼容性修复应以本地合成页面复现具体 Web API 或生命周期行为差异，
在相同页面输入和操作序列下与 Chrome 核对，以 API 返回值、事件顺序或标准
导航行为作为验收依据。第三方服务返回 captcha 或 redirect 不能代替这类回归验证。

初次离线核对使用 Python 标准库解析两份 HAR，核对条目数、时间、状态码与
JSON 结果，并静态阅读当前示例和 README。后续本地兼容性验证如下；未验证
线上结果变化。

## 本地兼容性验证（2026-12-12）

使用项目 `.venv` 的 CPython 3.12.12、源码树的 Python 包和已有
`pyv8c/pyv8/_pyv8.abi3.so` 扩展。没有修改或重建原生扩展。
Chrome 对照使用本机 Google Chrome 159.0.8154.58。

第一次对照运行因缺少 Playwright，39 项全部跳过，不能算通过。
随后从现有 `uv.lock` 导出 reference extra 的依赖约束，以 `uv pip install`
补齐 Playwright 1.65.2 和 greenlet 3.5.6；没有更改依赖声明和锁文件，也没有
下载浏览器。以下复跑全部实际执行，没有跳过。

在仓库根目录运行：

```bash
.venv/bin/python -m pytest -c pytest.ini \
  pyv8c/tests/repros/test_resource_loading_vs_chrome.py \
  pyv8c/tests/repros/test_redirects_vs_chrome.py \
  pyv8c/tests/repros/test_execution_model_vs_chrome.py \
  -q -ra --maxfail=3
```

结果：**39 passed in 12.38s**。两侧使用本地合成页面，覆盖请求模式与跨源
策略、Blob 访问、HTTP 重定向方法和请求体处理、重定向链、导航计数、初始
文档结构、脚本与微任务顺序、iframe 微任务队列及定时器行为。各测试有其
明确断言范围；通过不代表这些功能的全部行为均与 Chrome 一致。

另运行现有本地集成检查：

```bash
.venv/bin/python -m pytest -c pytest.ini \
  pyv8c/tests/integration/test_resource_loading.py \
  pyv8c/tests/integration/test_async_navigation_model.py \
  pyv8c/tests/integration/test_parser_scripts.py \
  pyv8c/tests/integration/test_resource_task_boundary.py \
  -q -ra --maxfail=3
```

结果：**102 passed in 4.45s**。这一组验证项目已有断言，没有运行 Chrome 对照。

合计 141 项通过。本轮未发现这些用例能够复现的框架缺陷，因此没有修改运行时、
环境档案或示例代码。这些结果不覆盖完整浏览器环境，不解释第三方服务的判定，
也不能证明已有原生扩展包含工作区所有尚未提交的 C++ 修改。
