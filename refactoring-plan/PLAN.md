# pyv8c Web API 建设计划

以当前 `src/` 和本机 145、154 两套 IDL 为基线。每批交付一段可用的页面行为。动态 IDL 负责暴露与反射，Rust 负责签名链接、对象状态、算法和生命周期，C++ 负责 V8 值转换、包装器和执行，Python 保留公开 API、工具和显式扩展。禁止为普通成员逐项增加 C++ 分支或 Python 中转。

## 路线

| 阶段 | 交付与验收重点 | 进度 |
|---|---|---|
| W0 | 普通 DOM 调用的类型化参数与异常协议。用真实成员验证对象、可空、布尔、可选参数、异常和重入 | 已完成 |
| W1 | 动态 DOM。创建、插入、移动、移除、替换和克隆节点，验证文档归属、身份和释放 | 已完成 |
| W2 | 选择器与集合。查询、匹配、最近祖先、静态和实时集合共用 W1 的树 | 已完成 |
| W3 | 事件循环和时间。复用 owner 唤醒和 V8 微任务队列，补齐定时器、单调时钟、嵌套与文档取消 | 待实施 |
| W4 | 事件与观察。复用 EventTarget，沿动态树捕获与冒泡，加入常用事件、MutationObserver 和微任务顺序 | 待实施 |
| W5 | 数据对象。补齐 URL、URLSearchParams、Blob、File、编解码、structuredClone 和传输校验 | 待实施 |
| W6 | 页面网络。基于已有 Rust 网络实现 Headers、Request、Response、Fetch、XHR、AbortController，验收 Promise、取消与迟到响应 | 待实施 |
| W7 | 文档加载和 iframe。统一解析与动态脚本、阻塞和 defer 顺序、父子导航、同源限制、文档替换 | 待实施 |
| W8 | 样式和布局。声明解析、规则匹配、级联、计算值、失效、几何及布局共用一份树和样式状态 | 待实施 |
| W9 | Worker 和跨 Realm 通信。独立 owner、MessageChannel、MessagePort、克隆传输与终止 | 待实施 |
| W10 | 其他浏览器能力。按页面缺口拆分 Storage、Canvas、SVG、媒体等，逐项定义范围和对照样例 | 待实施 |

W1 先打通建树到读回，W2 在同一状态上查询。W3 可以独立于选择器推进，W4 依赖树和调度。W6 复用 W3、W5，W7 再接动态资源。W8 复用 W2 的匹配器，W9 复用 W3、W5、W6。每批可根据 Trace 反映的实际阻塞调整优先级。

## W0 已完成：普通 DOM 成员调用协议

- [Web 领域](../src/rust/web/src/service.rs)声明参数与返回值。[链接器](../src/rust/bindings/src/plan/parameters.rs)核对动态 IDL 的签名、可选性、重载、默认值和字典形状，生成只读参数表。外部 Host SDK ABI 保持 16，IDL 归档不变。
- [V8 转换](../src/cpp/bridge/service.cpp)先检查接收者和最少实参，再从左到右转换。支持字符串、可空字符串、节点、可空节点、可选布尔和字符串、单个默认 false 的布尔字典字段、节点或字符串变参。前四项用栈内存，超出时按需分配。转换可以重入 JS，失败保留原始抛出值，不执行后续写入。[Rust 会话](../src/rust/bindings/src/service.rs)验证参数标签、节点句柄和文档身份后才借用树。
- 验证成员：`Node.contains/isSameNode/getRootNode`、`Element.toggleAttribute`、`DOMException` 构造和 `name/message/code`。修正 `textContent = null`、非法属性名和重复派发同一事件的错误行为。调用方的 JS 转换失败和领域返回的 DOMException 走不同通道。异常原型来自方法所在 Realm，返回节点身份来自接收者所属文档。
- 范围：先支持普通 HTML 与 light DOM。读取 `composed` 但没有 ShadowRoot 穿透行为。变参测试覆盖六个混合实参。`append`、`insertBefore` 已在 W1 实现，`setAttributeNS` 仍只验证签名。暂不覆盖完整 Web IDL 类型、全部重载、Trusted Types、孤立 UTF-16 代理项无损处理和异常堆栈保真。

### W0 验收

- 复用 `build/runtime-ninja`，Rust 工作区 10 项、原生 3 项、SDK 2 项通过。单份 wheel 在 Python 3.15 和 3.15t 各通过 14 项 pytest 及 wheel 验收，布局与 PyO3 审计通过。
- [同页探针](../tools/compare_chrome.py)对照 Chrome 145.0.7632.162（896 个接口）与 154.0.8030.0（917 个接口），每版两种解释器分别跑关闭 Trace、bindings、deep，12 组全部一致。[原生测试](../src/tests/bindings.cpp)另验双 Realm 的文档归属、包装器身份、异常原型及变参转换。
- `tools.idl.audit` 逐项对比两版各新增 8 个 rust_service 动作（31 → 39），其余路由不变。证据保存在本机 `build/runtime-ninja/w0/` 的 build.log、python.log、两个版本的 JSON 与 parity/ 中。

## W1 已完成：动态 DOM

- **一棵活动树。** [文档解析](../src/rust/core/src/document.rs)沿用 scraper / html5ever，保留命名空间。初始快照通过预序、引用校验后，[Arena](../src/rust/web/src/tree/arena.rs) 接管节点。会话内 `NodeId` 由槽位和代次组成，文档本身也是节点。父节点、位置与有序子列表决定当前树序，文档根、head、body 都按当前关系读取。
- **创建和变更。** [创建](../src/rust/web/src/tree/create.rs)支持普通 HTML 元素、基本命名空间、Text、Comment、DocumentFragment 和 `createHTMLDocument`。[变更入口](../src/rust/web/src/tree/mutation.rs)统一处理插入、同父重排、移除、替换、片段展开、字符串转文本、重复实参和文档层级检查。参数转换可执行用户 JS，转换后重新校验；保留转换本身已造成的副作用。结构、属性和文本有独立版本，子列表变更点保留前后兄弟和增删信息，供 W4 后续接入。
- **克隆和收养。** `cloneNode`、`importNode` 创建新身份，不复制 expando 或监听器。克隆文档不继承页面 Cookie。收养和跨文档插入更新整棵子树的文档归属，保留已暴露包装器的 Realm、身份和监听器。145 的布尔入参和 154 的 `ImportNodeOptions.selfOnly` 由[签名链接](../src/rust/bindings/src/plan/parameters.rs)区分。
- **释放。** [Rust 可达关系](../src/rust/bindings/src/service/graph.rs)记录对象句柄、节点、集合和组件根的关系；[V8 堆内引用](../src/cpp/bridge/links.cpp)维持可观察身份。脱离子树可由子孙或集合保活，最后一条引用消失后弱回调释放根。重用槽位拒绝过期代次；未暴露且无根引用的节点在变更结束时回收。

## W2 已完成：选择器与集合

- **匹配器。** 直接依赖锁文件已有的 `selectors 0.41.0`、`cssparser 0.38.0` 和 `precomputed-hash`，未升级依赖。[ElementRef](../src/rust/web/src/tree/selector.rs)直接借用活动树。每次调用共用一次解析和匹配缓存，不保留跨变更的内部指针。Document、Element 和 DocumentFragment 的查询按树序返回，`matches` 与 `closest` 以原接收者为作用域。
- **语法和状态。** 支持常用组合器、属性、`:scope`、`:is`、`:where`、`:not`、`:has`、`:nth-child(... of ...)` 等；常见伪元素不返回 DOM 节点。对两版 Chrome 不接受的属性选择器 `s` 标志，严格选择器报 SyntaxError，宽容列表只舍弃非法分支。[表单状态](../src/rust/web/src/tree/forms.rs)由属性和伪类共用，覆盖复选、单选互斥、选中项和禁用继承等。
- **集合。** [Collection](../src/rust/web/src/tree/collection.rs) 区分每次新建的静态 `querySelectorAll`、实时 `childNodes` / `children` 和按标签、命名空间、class、name 筛选的实时集合。静态列表只保存节点身份及其当前根的保活关系；根改变时先建立完整的新引用集合再发布。实时列表按结构与相关属性版本刷新。`item` 越界返回 null，索引越界返回 undefined。
- **桥接。** Host SDK 仍为 16，IDL 归档不变。Rust 按 IDL 校验集合处理器，决定成员、名称和版本差异。[V8 拦截器](../src/cpp/bridge/indexed.cpp)处理特殊属性与枚举，和 deep Trace 复用同一入口；迭代沿用数组内建。

### W1、W2 验收

- 增量复用 `build/runtime-ninja`：Rust 工作区 11 项、原生 3 项、SDK 2 项通过。单份 wheel 在 Python 3.15、3.15t 各通过 14 项 pytest 与 wheel 验收，布局和 PyO3 审计通过。双版本[原生测试](../src/tests/bindings.cpp)各重复 5 轮，覆盖双 Realm 收养、仅保留子节点、仅保留静态列表、64 个脱离根重新挂载及强制 GC。导航换文档见 [wheel 验收](../src/tests/wheel.py)。
- [同页对照](../tools/compare_chrome.py)：Chrome 145.0.7632.162 与 154.0.8030.0 × 两种解释器 × Trace 关闭、bindings、deep，12 组一致。另在 3.15t 每版补测 24 项，两版均无差异。两版相对 W0 各有 149 个动作由占位转入 Rust 服务，其他路由未变，详见[覆盖清单](../docs/WEB-API-BRIDGE-COVERAGE.md)。
- 使用 [整页基准](../tools/bench_navigation.py) 的本地服务与 worker，每种解释器一个进程，1 个 Browser、4 个 Profile、64 页，预热两次后 5 轮，每轮每页导航 4 次。各校验 4224 次请求。动态建树另测每次创建 128 个元素、收养 64 个、重新插入和查询；6 次文档导航各执行 10 次，首轮预热。以下为本次观测，未做与旧版本的配对比较。

| Python | 整页吞吐（页/s） | 整页 P95（ms） | CPU（ms/页） | 运行中 / 关闭后私有内存（MiB） | 动态操作中位 / P95（ms） |
|---|---:|---:|---:|---:|---:|
| 3.15 | 718.33 | 167.73 | 19.12 | 1258.32 / 48.73 | 2.16 / 2.95 |
| 3.15t | 708.60 | 167.75 | 18.97 | 1471.41 / 174.86 | 2.12 / 2.86 |

本地证据：`build/runtime-ninja/w12/` 下的 build.log、python.log、parity/、extra-*.json、routes-*.json、nav-*.json 和 dynamic-*.json。运行中内存取各轮结束时的中位数。

**边界。** 当前覆盖普通 light DOM 和同一 Isolate 内的文档。基本命名空间和常用 SVG 标签不等于完整 SVG、命名空间属性或 XML DOM。自定义元素升级、Shadow DOM、完整表单约束、用户交互状态和全部 CSS 选择器未覆盖。树变更入口尚不交付 MutationObserver，事件路径属 W4；动态脚本和 iframe 导航属 W7。

## 各阶段通用：未实现成员的默认行为（已完成）

优先实现常用能力。其余已暴露的成员走[原生占位](../docs/IDL.md#未实现成员)：普通方法和 getter 返回 undefined，setter 空操作，Promise 兑现为 undefined，合法构造器保留空实例。Rust 复用每页诊断计数，首个命中提醒；Trace 仍保留未实现分类。真实异常、非法调用和显式覆盖独立处理。内部绑定协议 v5，Host SDK 16、两版 IDL 归档和覆盖统计口径不变。

## 验收约定

- 增量复用 `build/runtime-ninja`。改领域行为先测对应 Rust crate 和 V8 集成。跨语言或发布边界变动执行完整构建、单 wheel 双解释器验证和布局审计。
- 用相同本地页面和脚本串行对照匹配的 Chrome 145、154。分别验证结果、异常、身份及适用的导航、GC、关闭场景。Trace 默认关闭，普通和深度模式另查观测是否改变行为。
- 以 `tools.idl.audit` 记录真实路由。接口出现、原型反射通过或 Python 覆盖不能计为原生行为已实现。占位仅在有实际行为时移除。
- 沿用整页和热点基准。优先解决可复现的明显回退、长期资源增长和算法复杂度问题。单独保留原始基线。

开发入口见[架构](../docs/ARCHITECTURE.md)、[开发规范](../docs/DEVELOPMENT.md)、[ABI](../docs/ABI.md)、[覆盖口径](../docs/WEB-API-BRIDGE-COVERAGE.md)和 [Trace](../docs/TRACE.md)。
