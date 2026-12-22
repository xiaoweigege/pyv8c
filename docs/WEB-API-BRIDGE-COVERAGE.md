# Web API 桥接与覆盖口径

IDL 能安装一个接口的反射表面，不等于它有可用行为。开发和报告必须区分以下状态，不能只报接口数或“已接线”数量：

| 状态 | 意义 |
| --- | --- |
| V8 内建 | 由 V8 提供的语言/标准内建；不是 pyv8c Web API 实现。 |
| Environment 固定值 | 来自有效 Browser/Profile Environment 的真实值。 |
| Rust 行为 | Rust capability 表存在对应的 receiver、签名与 route，实际领域逻辑由 Rust 执行。 |
| V8 专用 adapter | C++ 负责 JS 身份、包装器、回调、Promise resolver 或特殊 V8 机制；浏览器状态/决策仍由 Rust 管理。 |
| 明确占位 | 正确暴露 Web IDL 形状，但行为未实现；普通占位、Promise 占位和非法构造分开统计。[占位返回](IDL.md#未实现成员)不计为已实现。 |
| 行为已验证 | 以上任一实现有针对结果、错误、身份、时序/生命周期的可复现测试。只有这类证据能支撑行为兼容结论。 |

## 当前实现准则

- 普通同步成员由 Rust bindings linker 将 IDL 成员映射到 capability/route；C++ 通用桥完成 JS 转换，Rust 执行业务并返回结构化结果。已实现成员的完整列表以当前代码和生成报告为准；新增实现后在对应模块记录。
- Event、Promise、Window/frame、原生对象身份、回调和特殊属性可以需要专用 V8 adapter。adapter 不应承载重复的 DOM、网络、文档或生命周期业务状态。
- NodeList、HTMLCollection 等有稳定身份或活集合语义的返回值要使用原生对象协议，不能以数组快照假装成等价对象。
- Web API override 是用户显式 hook，不计作框架默认能力。

## 生成当前覆盖报告

    python -m tools.idl.audit --archive idls/145.0.7632.162.zip --output build/runtime/coverage/145.json
    python -m tools.idl.audit --archive idls/154.0.8030.0.zip --output build/runtime/coverage/154.json

审计将 IDL 成员按 Realm、接口、安装位置、成员和动作链接到当前 Rust capability，区分安装成员、调用槽、行为类别和未实现占位。报告是当前链接计划的快照，不证明每种行为已与 Chrome 一致。文件/route 变更后重新生成，不手工维护会过时的百分比。

## 当前 Window 实现范围

| IDL | 接口 | `rust_service` | `rust_effect` | `rust_data` | 普通未实现 | Promise 占位 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 145.0.7632.162 | 896 | 307 | 97 | 207 | 7772 | 394 |
| 154.0.8030.0 | 917 | 307 | 97 | 208 | 8102 | 394 |

[R1–R9](../refactoring-plan/PLAN.md#r1r9-验收)重新生成两版覆盖报告：动作分类与 W10 相同。跨 Realm 归属、通知顺序、延迟安装和缓存修正扩展已有行为，不另计成员。

### W10 存储、Canvas、SVG 与媒体查询

两版 Window 各有 67 个动作从普通占位转入 Rust，其中 59 个走 `rust_data`，8 个走 `rust_service`。动态属性拦截、CSS 条件求值和同一 getter 的跨窗口调用不另计。

| 范围 | 动作数 | 实际行为 | 限制 |
| --- | ---: | --- | --- |
| [Storage](../src/rust/web/src/storage.rs) | 8 | localStorage、sessionStorage、长度、键名查询、读写、删除与清空。支持具名和数字属性、UTF-16 及每来源 10 MiB 配额 | 仅存于内存，未实现跨进程持久化、第三方存储分区与 storage 事件。键序可能与 Chrome 的哈希表顺序不同 |
| [Canvas 2D](../src/rust/web/src/tree/canvas.rs) | 16 | 宽高反射、2D 上下文、纯色矩形、清除、透明度、绘图状态栈、重置和 PNG 导出 | 仅支持 alpha 选项，单边不超过 32767 像素，面积不超过 4096² 像素。未覆盖文字、图片、渐变、WebGL 和其他编码格式 |
| [SVG 几何](../src/rust/web/src/tree/svg.rs) | 40 | SVGPoint、SVGRect、SVGMatrix 工厂、可写数值、二维变换和 getBBox 快照 | 包围盒覆盖 rect、circle、line 及常见分组变换。未覆盖 path、文本、百分比和嵌套 viewBox |
| [媒体查询](../src/rust/web/src/tree/style/media.rs) | 3 | matchMedia、media 和 matches。保留的列表按当前 iframe 视口重新求值，设备尺寸和缩放取自 Profile | 未接入自动 change 通知、旧式监听器、系统偏好及样式表中的 @media 规则 |

[本机对照](../tools/compare_chrome.py)比较同一页面的存储键集合、原型冲突、iframe 退役、解码后的 PNG 像素、SVG 矩阵与错误、视口变化前后的媒体匹配。[生命周期回归](../tests/python/test_runtime.py)覆盖 Profile 隔离、同源并发写入、跨源导航以及配额或转换失败时的原子性。

### W8 样式和布局

双版本的 Window 链接计划各将 73 个普通占位动作转为 Rust 服务。属性读和写分别计数；动态 CSS 名称、已有 innerWidth / innerHeight 的子窗口行为修正和通用拦截器不另计。

| 范围 | 动作数 | 实际行为 |
| --- | ---: | --- |
| Window、Document、CSSStyleDeclaration | 13 | getComputedStyle、styleSheets、有序声明、值与优先级、只读错误 |
| Element、HTMLElement、SVGElement、DOMRectList | 19 | style 读写、offset/client/scroll 尺寸、矩形和列表 |
| HTMLStyleElement、HTMLLinkElement | 18 | 样式表关联、禁用状态、同源及跨源 HTTP(S) 应用、属性反射；跨源 `cssRules` 受 origin-clean 检查 |
| StyleSheet、CSSStyleSheet、StyleSheetList | 13 | 作者样式表、规则列表、插入和删除、所属节点 |
| CSSRule、CSSStyleRule、CSSRuleList | 10 | 样式规则、选择器、声明和序号访问 |

[版本对照](../tools/compare_chrome.py)覆盖真实页面读写、已用尺寸和动态变化，不能据此推断完整 CSS 属性表、任意选择器或像素级渲染兼容。分离节点 computed style 与 145 / 154 Chrome 一致为空；深树几何受 96 层上限影响。范围见[样式和布局](ARCHITECTURE.md#样式和布局)。

### W9 DedicatedWorker 与消息通道

Rust bindings 持有每个 owner 的端点、队列、transfer 与 Worker 状态；C++ 仅序列化 V8 值、发布接收 Realm wrapper 并执行 Rust 的事件/任务动作。已接通 DedicatedWorker classic HTTP(S)、Blob、data URL、MessageChannel / MessagePort、Window↔Worker 消息、Worker 错误通知、终止与导航/关闭取消。跨 owner 的消息为结构化数据和 transfer endpoint，不传活的 V8 或 Python 对象。

相对 W8，145 与 154 的 Window 链接计划各有 27 个动作从占位转为 Rust 路由：17 个 `rust_effect`、10 个 `rust_data`。当前覆盖报告按 IDL 声明语义计数；为 V8 实例模板复制的继承行仍会安装，但不会重复统计其祖先 slot。

已验证：重复 post 的顺序、transfer 后原 MessagePort 操作、端口连续转移及关闭、借用 Window.postMessage 的目标、消息派发后读取数据、`MessageEvent.isTrusted`、Worker→Window 与 Window→Worker 的 `source`、credentials 与 Cookie、失败资源的 `error` 事件，以及消息解码失败时 endpoint 回收。两版 Chrome 均显示 dedicated Worker 发出的 message `event.source === null`；加载失败的 error 事件为普通 `Event`，不是 `ErrorEvent`。

限制：module Worker、SharedWorker、ServiceWorker、importScripts、Worker 内网络请求 API 和跨 owner WindowProxy source 尚未实现。IDL 安装成员数包含为原生实例模板复制的继承属性；覆盖动作数按声明接口去重，二者不可混为一谈。

### W7 文档加载与子窗口

相对 W6，145 和 154 各有 40 个动作从普通占位转为 Rust 行为。已存在的 `window`、`frames`、`self`、`top`、`parent` 五条引用路由和窗口数字索引不重复计数。

| 范围 | 动作数 | 实际行为 |
| --- | ---: | --- |
| HTMLScriptElement | 12 | src、text、type、async、defer、noModule 的读写及经典脚本准备、执行和防重入；内容属性与 async IDL 状态分开，模块未实现时运行 classic nomodule fallback |
| HTMLIFrameElement | 6 | src、srcdoc 的读写，contentWindow、contentDocument 的身份与同源限制 |
| Document、Window | 5 | currentScript、defaultView、length、closed、frameElement |
| Node、HTMLBaseElement | 3 | baseURI 和 href，外部脚本、相对地址与继承基础 URL |
| Window、Document、HTMLElement | 14 | onload、onerror 和 Document.onreadystatechange 的 getter/setter，复用 EventTarget。脚本执行异常仍走引擎报告，未完整实现 Window 错误事件。 |

前四行是 `rust_service`，最后一行是 `rust_effect`。[同页对照](../tools/compare_chrome.py)覆盖分段可见性、阻塞与延迟脚本、子文档替换、跨端口读取和移除重插；[原生测试](../src/tests/bindings.cpp)验证包装器、GC 和安全异常；[宿主测试](../tests/python/test_runtime.py)验证取消、关闭与超时恢复。具体限制见[文档加载与子窗口](ARCHITECTURE.md#文档加载与子窗口)。

### W6 页面网络与取消

与 A1–A8 逐项核对，145 新增 103 个 Rust 动作，154 新增 104 个。其中 32 个动作转入 `rust_effect`，其余 71 / 72 个转入 `rust_data`，含 11 个 Promise 动作。两版的一个动作差异来自 154 的 `Request.isReloadNavigation` getter。计数按构造、读取、写入和调用分别统计，不代表支持完整规范。

| 所属接口 | 新增动作 145 / 154 | 行为范围 |
|---|---:|---|
| Headers | 11 / 11 | 构造、名称和值校验、追加和覆盖、删除、读取、实时迭代、forEach、请求和响应保护规则 |
| Request | 23 / 24 | 相对 URL、方法与常用初始化选项、请求头、派生 signal、快照、克隆及一次性正文读取 |
| Response | 18 / 18 | 构造、error / redirect / json、状态、类型、响应头、克隆、text / json / blob / bytes / arrayBuffer |
| Window | 1 / 1 | fetch，含 HTTP(S)、本 Realm 的 Blob URL、异常拒绝、取消与过期交付过滤 |
| AbortController、AbortSignal | 11 / 11 | reason 身份、throwIfAborted、abort / any / timeout、属性回调及已有 EventTarget 的主动解绑 |
| XMLHttpRequest、XMLHttpRequestEventTarget、ProgressEvent | 39 / 39 | 异步 open / send / abort、状态和头、文本 / JSON / ArrayBuffer / Blob 响应、超时、事件属性和进度字段 |

[本机对照](../tools/compare_chrome.py)覆盖成功、异常、取消、重入和跨端口 CORS。[宿主测试](../tests/python/test_runtime.py)用同步信号阻塞请求，检查导航、关闭、迟到回调、Cookie 和后续执行。[原生 GC 回归](../src/tests/effects.h)检查组合信号订阅的保活与回收。

**限制**：响应完整缓冲后才交付。`body` 流、`formData()`、`textStream()`、`targetAddressSpace`、XHR 的 `upload`、`overrideMimeType`、`responseXML`、`setAttributionReporting` 和 `setPrivateToken` 仍为占位。同步 XHR 和显式用户名密码参数返回 NotSupportedError。尚未实现完整请求缓存、流式传输、上传进度、文档响应解析或全部 RequestInit 策略；非空 integrity 请求拒绝执行。页面策略与宿主 `page.request()` 的区别见[架构说明](ARCHITECTURE.md#页面网络与取消)。

### A1–A8 边界复核

两版均与 W5 的逐操作报告一致（145：13,477 项，154：13,886 项，分类变化均为 0）。本批修正现有行为和状态归属，不增加覆盖数。

- [Rust 输入计划](../src/rust/bindings/src/plan/data.rs)决定参数组合、字典读取顺序、默认值和版本差异。[回调选项](../src/rust/bindings/src/plan/effects.rs)复用同一参数表。监听器的 signal 字段在 W6 接入主动解绑。
- [Rust 时间线](../src/rust/bindings/src/timing.rs)调度 Blob/File 读取，V8 只持有 resolver。Promise 占位、原生实现及显式覆盖遵循同一返回契约。结构化克隆策略和 MutationObserver 的记录队列均由 Rust 管理。
- [同页测试](../tools/compare_chrome.py)检查脚本同步派发与宿主派发的微任务顺序、观察者重入、参数转换顺序、传输失败和不同版本的 importNode 与可调整缓冲区。验收数据见[计划](../refactoring-plan/PLAN.md)。

### W5 数据对象

与 W4 逐个动作比对，两版均有 54 个普通占位、2 个 Promise 占位转入 `rust_data`。另有 11 个原 `rust_effect` 动作迁入同一通道，不计作新增能力。其余动作分类不变。`structuredClone` 的对象图处理依赖 V8，路由分类反映绑定入口。

| 接口 | 当前数据动作 | 新增行为 | 验证重点 |
| --- | ---: | ---: | --- |
| URL | 29 | 29 | 基址解析、组件修改、序列化、静态解析、Blob URL 创建与撤销 |
| URLSearchParams | 14 | 6 | 字符串、记录与序列初始化、双向更新、排序、实时遍历、getAll 与可选值 |
| Blob、File | 12 | 9 | 字符串与字节视图混合构造、切片、元数据、text、arrayBuffer、bytes |
| TextEncoder、TextDecoder | 9 | 9 | UTF-8 编码、encodeInto 边界、标签、流式解码、BOM 和 fatal |
| Window | 3 | 3 | atob、btoa、structuredClone 及 ArrayBuffer 转移 |

[同页对照](../tools/compare_chrome.py)、[克隆失败与嵌套分离](../src/tests/wheel.py)、[跨 Realm 与 GC](../src/tests/bindings.cpp)覆盖以上常用行为。Blob URL 已在 W6 支持同一文档读取。跨文档共享、Blob.stream / textStream、跨源隔离共享缓冲区与 Stream 转移未覆盖。MessagePort 转移见 W9。

### W4 DOM 事件与变更观察

与 W3 逐项比对，145 的 13,477 个动作、154 的 13,886 个动作各有相同的 17 个普通占位转为 Rust 行为。其余动作的分类不变。已有的 `dispatchEvent`、事件阶段和路径读取扩展到 DOM 树，不重复计入新增动作。

| 绑定 | 动作数 | 路由与验收 |
| --- | ---: | --- |
| CustomEvent 构造与 detail、Event.cancelBubble 和 returnValue 的 setter | 4 | `rust_effect`。保留 detail 身份，验证传播停止、默认动作取消和嵌套派发。 |
| MutationObserver 构造、observe、takeRecords、disconnect | 4 | `rust_effect`。按目标与临时子树检索，父子窗口共享通知批次；覆盖回调重入、Promise 顺序及终止恢复。 |
| MutationRecord 的 type、target、addedNodes、removedNodes、previousSibling、nextSibling、attributeName、attributeNamespace、oldValue | 9 | `rust_service`。验证移动前后的兄弟、静态 NodeList、节点身份及回收。当前普通属性的 attributeNamespace 为 null。 |

[本机 Chrome 对照](../tools/compare_chrome.py)覆盖普通 light DOM 的事件与变更顺序。[宿主测试](../src/tests/wheel.py)覆盖取消、导航和关闭，[原生测试](../src/tests/bindings.cpp)检查跨 Realm 保活与 GC。尚未覆盖 Shadow DOM 的事件重定向、完整 UI 事件族和命名空间属性。

### W3 定时器与时间基准

对比 W2，145 的 13,477 个动作和 154 的 13,886 个动作中各有 7 个普通占位转为真实路由。两版变更相同，其他动作不变。

| 绑定 | 动作数 | 路由与验收 |
| --- | ---: | --- |
| Window.setTimeout、setInterval、clearTimeout、clearInterval | 4 | `rust_effect`。函数和字符串、参数与 this、互相取消、重复与嵌套、微任务顺序、文档退役及 GC。 |
| Window.performance、Performance.now、Performance.timeOrigin | 3 | `rust_service`。每个 Window 返回同一个 Performance 对象，校验接收者、单调性、导航计时和时间基准。 |

验证见[同页对照](../tools/compare_chrome.py)、[导航与关闭](../src/tests/wheel.py)、[跨 Realm 及 GC](../src/tests/effects.h)。未覆盖 Performance Timeline、后台节流和渲染帧。

### W1、W2 动态树、选择器与集合

W0 至 W2 两版各有 149 个动作由普通占位改为 `rust_service`，包括 3 个构造、56 个方法调用、59 个 getter、31 个 setter。读写分开计数，V8 索引拦截与数组内建迭代不重复计为新动作。

| 行为组 | 新增动作 | 范围与证据 |
| --- | ---: | --- |
| Document、DOMImplementation、DocumentFragment | 34 | 创建、文档归属、根与片段、导入和收养、查找与集合。克隆文档不继承 Cookie。 |
| Element、Node、CharacterData、DocumentType、Text、Comment | 52 | 节点读写、插入、移动、移除、替换、克隆、邻接遍历、选择器与集合。 |
| HTMLCollection、NodeList | 5 | length、item、namedItem；按树序返回原包装器，区分静态和实时成员。 |
| input、textarea、select、option、button、fieldset、optgroup | 58 | 与状态选择器共享的表单属性和状态，含 checked、selected、disabled 等；不代表完整表单验证与交互。 |

W0 的节点比较、根查询、属性切换与 DOMException 继续保留。新增行为仅覆盖普通 light DOM、基本命名空间和同一 Isolate 的跨文档操作。自定义元素升级、Shadow DOM 和动态脚本加载不计入本批。验证入口见[建设计划](../refactoring-plan/PLAN.md)、[Chrome 同页对照](../tools/compare_chrome.py)及[双 Realm 与 GC 测试](../src/tests/bindings.cpp)。

## 变更时如何更新

新增成员后记录：IDL exposure 与签名、Rust capability 或 V8 adapter 的必要性、未实现范围、对应行为测试及 Chrome 对照版本。若仍只是反射占位，必须明确写“未实现”；若功能只在某个子集有效，写清输入和生命周期限制。Chrome 反射一致不能替代返回值/异常/跨 Realm/关闭行为验证。
