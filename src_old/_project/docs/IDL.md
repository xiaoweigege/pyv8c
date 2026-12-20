# IDL 从 Chromium 定义到 V8 调用

**E3 归档规则**：离线 `tools.idl.build` 生成 manifest.json 和 definitions.json，无需 Chrome。用 `python -m tools.environment.capture --chrome <同版chrome.exe> --idl <定义.zip> --runtime <运行.zip> --output <环境.json>` 生成含 exposure.json 的运行包和独立的普通环境。Browser 只加载运行包，按 ZIP 内容缓存计划；环境覆盖不参与链接。切换版本时显式传入对应环境以匹配 UA。


读代码时先分清三个时点。**构建框架**时登记可执行的原生能力，**创建 Browser** 时解析一份只读安装计划，**创建 Realm** 时按计划创建 V8 函数和原型。页面调用已安装的方法时，不再读取 ZIP 或遍历接口定义。

```mermaid
flowchart TD
    DB["Blink Web IDL 数据库和生成的 V8 绑定"] --> Extract["tools/idl/extract.py"]
    Extract --> Schema["schema-v2.json"]
    Schema --> Compile["tools/idl/compile.py"]
    DB --> Compile
    Compile --> Pack["tools/idl/package.py"]
    Compile --> Audit["离线证据 audit.json"]
    Pack --> Zip["idls/版本.zip"]
    Zip --> Capture["tools/environment/capture.py"]
    Chrome["同版本 Chrome"] --> Capture
    Capture --> Env["envs/版本.json"]
    Zip --> Wheel["tools/build_python.py 选择配对归档"]
    Env --> Wheel
    Routes["src/rust/idl/registry/mod.rs"] --> Cargo["src/rust/idl/build.rs"]
    Cargo --> Header["生成 binding_abi.h"] --> PlanView
    Cargo --> Native["编译进加载器的原生能力表"]
    Native --> Resolve["Browser 创建时由 Rust 解析"]
    Wheel --> Resolve
    Resolve --> Plan["ResolvedPlan"]
    Plan --> View["WindowPlan 只读视图"]
    View --> PlanView["C++ BindingPlanView"] --> Installer["BindingInstaller"]
    Installer --> Window["Window 模板和 V8 Context"]
    Window --> Install["每个 Realm 安装接口、原型和对象槽"]
    Install --> JS["页面 JavaScript"]
```

## 1. 先找对输入

| 位置 | 回答的问题 | 什么时候更新 |
|---|---|---|
| [idls/](../idls/) | Chromium 声明了什么，Blink 如何安装 | 更新引擎定义或修正提取规则 |
| [envs/](../envs/) | 设备、语言、视口、屏幕与 Navigator 默认值 | 普通环境变化 |
| [registry/mod.rs](../src/rust/idl/registry/mod.rs) | pyv8c 能处理哪些操作和特殊对象 | 增加或调整原生实现 |
| [src/pyv8c/web_api_overrides.py](../src/pyv8c/web_api_overrides.py) | 配置已有 Web API 成员的覆盖行为 | 调整公开覆盖 API |

### 提取定义

在仓库根目录执行 `python -m tools.idl.build`。[统一入口](../tools/idl/build.py) 调用 [extract_document](../tools/idl/extract.py)，从 Chromium 的 `web_idl_database.pickle` 读取继承、类型、重载和特殊声明，从生成的 V8 C++ 绑定提取构造器、成员安装位置、标志和模板处理器。中间产物为 `build/idl154/schema-v2.json`，仅用于离线提取与审计。

[编译器](../tools/idl/compile.py) 校验生成文件摘要，读取[表外安装](../tools/idl/specials.py)，将声明、构造器形状、访问器、Promise、内建方法和 Symbol 编译为标准安装候选。`normalized/audit.json` 只供离线追溯。[打包器](../tools/idl/package.py) 仅将 `normalized/definitions.json` 和含有构建来源、计数与定义摘要的 `manifest.json` 写入 ZIP v3。环境采集器从 manifest 读取 Chromium 版本和 `idl_sha256`，无需读取原始提取快照。

提取需要对应 Chromium 构建产物，无需启动 Chrome。使用现成归档构建 wheel 时可以跳过提取。路径选项和单步命令见 [IDL 工具说明](../tools/idl/README.md)。

### 采集环境

[采集器](../tools/environment/capture.py) 用定义包列出探测对象，在同版本 Chrome 回环页面和 DedicatedWorker 中执行 [probe.js](../tools/environment/probe.js)。探针按 `Reflect.ownKeys()` 顺序读取属性描述符，不调用被采集的 getter。输出分别写入运行 ZIP 的 exposure.json 和独立的普通环境 JSON。

- 普通环境 JSON 保存设备、语言等普通配置。修改这些值不改变绑定计划缓存键。
- 运行包内 `exposure.json` 的 `bindings`，包含定义摘要和各 Realm 的接口表。它与 `browser.new_profile()` 创建的会话相互独立。暴露数据按 `interface`、`prototype`、`instance` 保存可见键和顺序。[Rust 差分规则](../src/rust/idl/src/exposure/delta.rs)从同一位置的主世界定义重建描述符；不能唯一推导或与实测不符时保存完整描述符。全局顺序来自根接口的 `instance`。

[采集校验](../src/rust/idl/src/exposure/capture.rs)在写入前将 Window 和 DedicatedWorker 的完整观测还原为 JSON，与原始探针逐字段比对。运行时直接链接有序键和描述符差异，不重建整份观测 JSON。

当前只有 Window 生成可执行计划。缺少 `exposure.json` 的定义包只能用于离线工具；Browser 拒绝加载。采集与验证见 [环境工具说明](../tools/environment/README.md)。

### 登记原生能力和打包

[registry/mod.rs](../src/rust/idl/registry/mod.rs) 统一汇总 [DOM](../src/rust/idl/registry/dom.rs)、[Window 与计时](../src/rust/idl/registry/window.rs) 和[事件](../src/rust/idl/registry/events.rs) 的成员登记。[操作表](../src/rust/idl/registry/operations.rs) 中的 `operations!` 定义稳定的 V8 回调编号，`MEMBERS` 按接口和安装位置登记方法、属性与 Realm 引用。`CONSTRUCTORS`、`GLOBALS`、`ANCHORS` 分别登记构造器、全局键和接口锚点。回调号与 `DomOperation` 请求协议相互独立。

[build.rs](../src/rust/idl/build.rs) 在 Cargo `OUT_DIR` 生成链接器匹配表、Host 常量、C++ 声明和审计快照。CMake 调用 [bindings 导出程序](../src/rust/idl/examples/bindings.rs)，将 `binding_abi.h` 写到本次构建目录的 `generated/`。头文件声明 `BindingOp`、`GlobalKey`、`Anchor` 和事件分派判断。日常构建无需手工生成文件，运行时不读取登记 JSON。

新增回调时，在 `operations!` 末尾追加名称即可自动取得下一编号；事件适配入口标记 `Event`。不要重排已发布编号或填补空号。停用的编号加入 `RETIRED`，保留原枚举项。用 `Operation(操作, length)`、`Attribute(get, set)` 或 `Reference(目标, 类型)` 登记成员，再实现对应的分派逻辑。构建检查编号、重复成员与回调签名，链接器核对安装位置、函数长度、属性和对象类型。未登记成员沿用原生占位。执行[静态审计](../tools/idl/README.md)可检查定义、分派及指定环境下未使用的成员。

[wheel 构建脚本](../tools/build_python.py) 默认按 [default.txt](../idls/default.txt) 选择版本，也接受 `--idl-version`。它将两份归档映射到包内固定路径。

| 仓库 | wheel 内 |
|---|---|
| `idls/<版本>.zip` | `pyv8c/idl/idl.zip` |
| `envs/<版本>.json` | `pyv8c/envs/default.json` |

仓库已验证 145.0.7632.162、154.0.8030.0 两版在同一进程并发运行。`Browser()` 读取安装包内资源。`Browser(*, idl_path=None, environment=None)` 允许分别指定 ZIP v3 与环境 JSON v2，接受字符串或 `Path`，相对路径从当前工作目录解析。未指定的一侧仍使用安装包内文件，不根据 ZIP 名猜测环境。切换版本时同时传入对应的两份文件。缺失、损坏、版本或定义摘要不符均抛 `NativeError`，不会回退。切换 IDL 不会切换内嵌 V8，也不会自动补齐缺失的原生能力。

## 2. Browser 创建时生成计划

```python
from pyv8c import Browser

with Browser(idl_path="idls/154.0.8030.0.zip",
             environment="envs/154.0.8030.0.json") as browser:
    print(browser.idl_version)
    profile = browser.new_profile(environment={
        "locale": {"languages": ["fr-CA", "fr"]},
        "viewport": {"width": 1024, "height": 768},
    })
    print(profile.environment["locale"])
    page = profile.new_page()
    print(page.evaluate("[navigator.language, innerWidth].join()"))  # fr-CA,1024
```

`bindings` 决定成员是否存在。普通环境提供已暴露属性的值，不改变原型或共享计划。Profile 和 Page 不能重选定义或绑定。磁盘文件的变更只影响后续 Browser。

同步和异步入口均使用 `Browser(environment=...)` 指定默认值，`browser.new_profile(environment=...)` 覆盖当前 Profile。两处都接受普通字典、UTF-8 JSON 文件路径（字符串或 Path）或 `None`。例如 `{"locale":{"language":"fr"}}` 只修改语言；省略时继承上一级。`browser.environment` 和 `profile.environment` 返回独立副本。接口暴露由运行 ZIP 中的 `exposure.json` 决定。环境文件不再包含 `bindings` 或版本摘要。

[Rust 设置表](../src/rust/idl/src/environment.rs) 按成员编号关联以下字段。`new_profile(environment=...)` 按组内字段合并，数组整体替换。未知字段、类型错误及不合法的数值在创建 Profile 时拒绝。Browser 和 Profile 的 `environment` 均返回独立副本。

| 配置组 | JavaScript 属性 |
| --- | --- |
| `navigator` | Navigator 的 userAgent、appVersion、platform、vendor、webdriver、onLine |
| `device` | Navigator 的 hardwareConcurrency、deviceMemory、maxTouchPoints |
| `locale` | Navigator 的 language、languages |
| `screen` | Screen 的 width、height、availWidth、availHeight、colorDepth、pixelDepth |
| `viewport` | Window 的 innerWidth、innerHeight、outerWidth、outerHeight、devicePixelRatio |

配置字段使用 [采集脚本](../tools/environment/settings.js) 的下划线命名。Profile 只提供 `language` 时自动创建单项列表，只提供 `languages` 时取首项作为 `language`，同时提供时必须一致。显式 `profile.web_api_overrides` 成员覆盖优先。每个 Realm 使用自己的 V8 值，`navigator.languages` 在同一 Realm 中返回同一个冻结数组。导航替换后重新安装，iframe 当前使用默认内视口 300 × 150，未接入布局计算。

Rust 在创建 Profile 时合并一次设置，同一快照生成 Realm 属性与 HTTP 会话默认头。`navigator.user_agent` 对应 `User-Agent`，`locale.languages` 按语言族补基础语言、去重并逐项降低权重（最低 0.1）。例如 `fr-FR` 对应 `fr-FR,fr;q=0.9`。每跳在拦截器及缓存查找前补缺，预检也带默认值。显式请求头优先，`profile.web_api_overrides` 的 JS 覆盖不会反向修改网络配置。屏幕和视口不生成额外请求头，设置不改变设备或网络连通性。

`locale.timezone` 仅记录采集值。V8 15.4 的 `DateTimeConfigurationChangeNotification` 能通知缓存刷新，但不能给 Isolate 指定默认时区。ICU 默认时区由进程共享，切换会影响并发 Profile。保留系统默认，拒绝 Profile 更改时区；可显式指定 `Intl.DateTimeFormat` 的 `timeZone`。需要不同默认时区时优先使用隔离进程，后续若改引擎，需同时验证 Date、Intl、夏令时及跨 Realm 缓存。

1. [PyO3 Browser 构造函数](../src/rust/pyv8c/src/browser.rs) 通过 [InterpreterState::create](../src/rust/pyv8c/src/shutdown.rs) 选择路径，仅默认文件以扩展模块所在目录为基准。
2. [BrowserConfig::from_input](../src/rust/idl/src/config.rs) 分别加载环境和[绑定计划](../src/rust/idl/src/plan.rs)，[Exposure::parse](../src/rust/idl/src/exposure.rs) 校验包内暴露数据。[计划缓存](../src/rust/idl/src/cache.rs)的键是运行 ZIP 字节的 SHA-256。命中后复用计划，仍有文件读取、环境解析与摘要计算。
3. 未命中时，[IdlPackage::from_bytes](../src/rust/idl/src/archive.rs) 校验归档目录、压缩流、CRC、格式、摘要和计数。解析器校验版本及环境绑定的定义摘要。已有绑定与定义不匹配会报错。
4. Rust 链接成员时同时记录环境字段与 getter 的映射，缓存命中后不再扫描成员表。计划中不含具体环境值。[Host::create](../src/rust/host-client/src/host.rs) 持有 [SDK 配置租约](../src/rust/host-client/src/config.rs)，`Arc<ResolvedPlan>` 由 [SDK 内部配置](../src/rust/core/src/abi/config.rs) 持有，缓存只保留弱引用。相同输入的存活 Browser 可共享计划，V8 对象仍归各自 Realm 所有。

### Rust 链接器分工

链接器先处理 Window 根接口，保留其全局名称索引，再按父接口优先的顺序逐个处理其余接口。每个接口只建立一次主世界候选索引。同一个临时行同时提供定义引用和类型化描述符，供校验和能力登记使用。普通接口处理完即可释放临时行。DedicatedWorker 只逐条验证，不分配绑定表。计划中只保留自有数据，释放定义和环境后仍可使用。

| 源码 | 关键入口 | 职责 |
|---|---|---|
| [linker/mod.rs](../src/rust/idl/src/linker/mod.rs) | `build` | 选取实测 Window 暴露，校验摘要，管理字符串池，组装计划 |
| [linker/interface.rs](../src/rust/idl/src/linker/interface.rs) | `Builder::interfaces` | 父接口优先排序，确定构造器形状、成员区间、namespace 和关键接口索引 |
| [environment/delta.rs](../src/rust/idl/src/exposure/delta.rs) | `Surface::visit`、`Surface::link` | 按位置与键查找候选，读取定义或实测描述符，校验重复键与非法引用 |
| [linker/member.rs](../src/rust/idl/src/linker/member.rs) | `Builder::install_members` | 核对描述符、常量配对和迭代器身份，按实测顺序连接原生能力 |
| [linker/capability.rs](../src/rust/idl/src/linker/capability.rs) | `Builder::bind_member` | 校验实现位置和类型，分配原生操作编号、对象槽，保留未实现成员的占位路径 |

[view.rs](../src/rust/idl/src/view.rs) 将计划借给 [WindowPlan](../src/abi/idl_plan.h)。视图 ABI 8 包含字符串、接口、成员、全局访问器、对象类型、模板行索引和关键接口索引七段数据。[SDK](../src/rust/core/src/abi/sdk/mod.rs) 持有配置的共享计划，建页时向引擎借出视图，[BindingPlanView](../src/cpp/idl/plan_view.cpp) 检查布局并借用只读数据。C++ 不保存临时视图指针，也不解析定义包。Profile 的固定值 JSON 在 Realm 创建时解析为 V8 值。Rust 执行组在 V8 会话销毁后释放计划租约。

## 3. Page 和 Realm 创建时安装 V8 对象

[Profile.new_page](../src/rust/pyv8c/src/browser.rs) 进入 [SDK](../src/rust/core/src/abi/sdk/mod.rs)。owner 创建页面与文档，绑定 Realm，安装接口，然后附加 Profile 策略。新文档和 iframe 的入口分别见 [document_loader.cpp](../src/cpp/web/document/document_loader.cpp) 和 [frame_bindings.cpp](../src/cpp/web/document/frame_bindings.cpp)。

| 阶段 | 代码 | 主要行为 |
|---|---|---|
| 建立全局对象 | [RealmRegistry::Bind](../src/cpp/runtime/realm_registry.cpp)、[window_context.cpp](../src/cpp/idl/window_context.cpp) | 选择 Agent 微任务队列，准备 EventTarget、WindowProperties、Window 模板，创建 Context 和 WindowProxy，安装特殊全局引用，在 Context 槽位保存 Realm ID |
| 接入 DOM | [WebSession::Install](../src/cpp/web/realm.cpp) | 检查 owner 和 Realm，提供 EventTarget 模板、原生分派函数与回调数据工厂，安装后登记 Web 会话并创建 Document 包装器 |
| 组织接口安装 | [BindingInstaller::InstallInterfaces](../src/cpp/idl/installer.cpp) | 第一遍创建继承模板和 namespace，登记常用模板槽。第二遍按计划发布构造器或惰性数据属性。最后登记 Realm 单例模板 |
| 定义具体属性 | [members.cpp](../src/cpp/idl/members.cpp) | `ConfigureConstructor` 控制 prototype 形状，`InstallTemplateMembers` 按索引处理静态和实例模板，`InstallObject` 统一安装原型和命名空间，`MemberTemplate` 按调用目标和操作适配器选择 V8 回调 |
| 应用扩展 | [policy.cpp](../src/cpp/idl/policy.cpp) | 处理固定值、未实现诊断、显式 Python 回调和 Promise 拒绝 |

[BindingInstaller](../src/cpp/idl/installer.h) 在栈上借用只读计划和 Isolate。普通接口安装时由 WebSession 通过 `NativeAdapter` 一次传入分派入口、数据工厂和会话。延迟构造器只保存接口索引及所需的 V8 模板和父构造器。首次读取时，V8 回调进入定义属性的 Realm，从该 Isolate 的 V8Runtime 取得计划，再创建临时安装器。回调不保留安装器地址或适配器。

扩展按接口名二分查找，再校验对应成员。Profile 第一次建页时合并环境、固定值和回调，随后复用只读配置。每次建页单独生成 FFI 视图，各 Realm 独立持有 V8 值。

**谁决定安装方式？** [安装策略](../src/rust/idl/src/linker/installation.rs) 区分 Context、命名空间、立即或延迟实例化的构造器和 Location，输出模板行索引与原型连续区间。两处发布的常量共用一行。[成员链接器](../src/rust/idl/src/linker/member.rs) 确定属性形状和位置，[能力链接器](../src/rust/idl/src/linker/capability.rs) 指定接收者、方法或 getter 的目标及独立的 setter 目标。例如原生 getter 可以配占位 setter；无 setter、可扩展占位和不可覆盖的引用写入彼此不同。Rust 与 C++ 的类型枚举由[同一构建脚本](../src/rust/idl/build.rs)生成。构造器函数、原型对象和实例始终按 Realm 创建。

**模板何时创建和复用？** Rust 按父接口在前的顺序计算 `TemplatePolicy`。C++ 安装普通接口时直接读取该字段。Context 引导和命名空间仍走各自的安装入口。

| 策略 | 运行时行为 |
|---|---|
| `Realm` | 只在当前 Realm 安装。需要本地回调数据或继承这些模板的接口不能进入共享缓存 |
| `Session` | 同一 WebSession 内复用 FunctionTemplate。构造器必须走 Policy，父链可复用，静态和实例模板成员的读写入口均不捕获原生会话 |
| `Deferred` | 首次读取全局构造器时才在定义它的 Realm 创建模板。仅限允许延迟安装的叶接口，构造器走 Policy 且没有模板成员 |

`InstallPhase::DeferredConstructor` 只决定构造器的首次实例化时机。有静态或实例模板成员时，仍要先准备模板。模板缓存只保存在当前会话的 Isolate 内，不写入可跨 Browser 共享的 Rust 计划。

**为什么原型要单独安装？** V8 会自动创建 `prototype.constructor`。在模板里预留同名属性会与它冲突。当前安装器取得真实原型，移除默认槽，按成员顺序重新写入同一个构造器。迭代器 Symbol 直接引用对应方法或当前 Realm 的数组内建函数。这样可以同时保留键序、描述符与函数身份。逐项定义属性会增加 Realm 创建成本。

**哪些接口按需创建？** 链接器将符合条件的末端接口标记为 `DeferredConstructor`。继承父接口、关键模板、Realm 单例引用以及原型涉及原生分派、数组内建或方法别名的接口保持立即安装。模板在建页时绑定；全局属性按原顺序和标志发布。第一次读取或反射数据值时，V8 在定义它的 Realm 创建构造器并安装原型，沿用原父构造器，不重新读取可被页面替换的全局名称。不同 Realm 不共享 JS 对象。遍历全部构造器仍需承担完整实例化成本。

## 4. 原生成员的适配器与执行入口

Rust 链接器为每个原生成员生成 AdapterKind。普通 DOM 读取和写入（包括 Node 属性、文本属性、反射属性及简单 Document 成员）统一进入 Element/Node 通用入口，再由生成的 BindingOp、签名和结果类型调用 Rust dispatcher；不再为 NodeProperty 或 Text 建独立执行入口。Frame、Observer、Event、Timer、Performance、Resource 等确实需要 V8 对象身份、回调或专用生命周期的成员保留专用适配器。未分类的原生操作在链接阶段拒绝生成计划。

Chrome 对照 fixture 检查同步嵌套事件、重复派发、Promise 与 queueMicrotask、MutationObserver 检查点、定时器取消、嵌套定时器和回调微任务。精确顺序断言在 compare_chrome.py，两侧原始轨迹保存在 build/r4-adapters/。

## 5. 跟踪一次 JavaScript 调用

以 `document.createElement('div')` 为例。

```text
Document.prototype.createElement
  → WebSession::Dispatch<&WebSession::InvokeElement>
  → C++ 参数转换、生成 WebArgument
  → pyv8c_web_call
  → Rust DOM element
  → 返回节点句柄，C++ 在所属 Realm 包装为 V8 对象
```

- **安装前**，[方法登记](../src/rust/idl/registry/operations.rs) 将 Document 的 createElement 映射到 CreateElement。Rust 将其解析为原型方法及原生操作编号。
- **调用时**，[分派器](../src/cpp/web/bindings/dispatch.cpp) 读取预先绑定的数据，[参数转换](../src/cpp/web/dom/element_bindings.cpp) 准备请求，[Rust ABI](../src/rust/core/src/abi/dom.rs) 分派到 [DOM 实现](../src/rust/core/src/dom/mod.rs)。[对象注册表](../src/cpp/web/dom/object_registry.cpp) 连接节点句柄和 V8 对象。该方法不经 Python 转发。
- **没有原生实现时**，普通占位抛出名为 `NotSupportedError` 的错误，Promise 占位返回拒绝的 Promise。Profile 固定值在原生层读取，显式注册的成员回调才进入 Python。接口可见不意味着功能已经实现。

## 6. 验证与定位

在仓库根目录执行。第一条命令需要 Rust 工具链，第二条还需要安装 Playwright 的启动解释器、匹配版本的 Chrome 和安装待测 wheel 的 Python。

```powershell
python -m tools.environment.verify
python -m tools.environment.compare --chrome build/idl154/cft/chrome-win64/chrome.exe `
    --python build/idl154/env315/Scripts/python.exe --output build/compare315
```

| 现象 | 优先检查 |
|---|---|
| Browser 创建时报版本或摘要错误 | 安装包内 ZIP、环境 JSON 是否来自同一组归档 |
| 缺少接口或方法 | 先查 envs 中的 Window 实测记录，再查 IDL 声明和成员解析 |
| 方法存在但报未实现 | 检查 bindings 登记、能力形状校验、Profile 扩展策略 |
| 键序、描述符或函数身份不同 | 对比输出的 chrome.json 和 host.json，再检查成员计划与 V8 安装阶段 |
| 原型正确但操作返回错误 | 检查 C++ 参数转换、Rust 操作及包装器生命周期 |

反射对照覆盖默认环境列出的 Window 接口及原型，不能据此推断全局键序、所有实例、Worker 或具体 Web API 行为完全一致。当前验收结果和后续工作见[重构计划](../refactoring-plan/proposal.md)。

## 跨 Realm 接收者

Rust 在链接时为接口和实例成员选择接收者类型。视图 v7 在接口记录偏移 30 存放接收者类型，偏移 31 存放模板策略。记录仍为 32 字节。IDL ZIP 不变，Host 和 PyO3 需配套构建。

[ResolveReceiver](../src/cpp/idl/receiver.cpp) 从实际接收者定位 Context。Window 按全局对象身份验证，受支持的实例使用所属 Realm 保存的 FunctionTemplate 校验，并检查安全令牌。借用 getter 访问的引用和固定值取自接收者的 Realm。静态成员无需实例，其他接口继续使用 V8 Signature。关闭后会话相关操作仍需通过各自的生命周期检查。

## 普通 DOM 方法的登记

非节点对象也能使用相同声明。以 [Response](../src/rust/core/src/dom/web_api/response.rs) 为例，Rust 状态实现 `NativeObject` 并声明所属 `Receiver`。在活动 Realm 登记后，C++ 通过 `ObjectRegistry::Wrap(id, false)` 创建或复用对象。普通 getter 通过 `dom.native::<T>(id)` 读取相同状态。绑定计划中的 `Element` 是通用入口的历史名称，实际品牌由接收者模板和 Rust 类型共同校验。

Element 和 Node 的普通同步成员优先在 [element.rs](../src/rust/core/src/dom/web_api/element.rs) 或 [node.rs](../src/rust/core/src/dom/web_api/node.rs) 内登记和实现。下面是两个已有成员。

```rust
// properties
"nodeType" NodeType = 30 -> Integer {
    Value::Integer(dom.node(id)?.kind as i32)
}
// methods
"getAttribute" GetAttribute = 7 (key: String) -> NullableString Read {
    dom.attr(id, key)?.map_or(Value::Null, Value::String)
}
```

在对应接口的 `properties` 或 `methods` 段添加一条声明。显式指定稳定编号，已有编号和退役编号禁止复用。可写属性在 getter 后接 `set`，参见 `className`。方法的 `Read` 只能借用只读 DOM，`Write` 和 setter 还可修改状态并填写 `effects`。参数名来自声明，类型沿用已有转换表。运行时链接器仍按 IDL 包决定成员是否可见。

[声明宏](../src/rust/core/src/dom/web_api/members.rs) 在 IDL 构建和 core 编译时分别展开。构建器只使用签名生成登记、解码和参数转换表。core 将实现展开到同一个穷尽匹配中。修改方法体后生成器会重新检查声明，绑定头内容相同时保留原文件。新增不支持的类型、接收者或引擎行为仍需扩展协议。

其他接口和共享成员仍使用集中登记。以两个独立的 unsigned long 参数为例，在 [operations.rs](../src/rust/idl/registry/operations.rs) 的方法段声明：

    SubstringData = 138 Element ["CharacterData"] "substringData" (Parameter::UnsignedLong, Parameter::UnsignedLong) -> String => Read,

这里 Element 表示复用节点适配器，实际接收者由接口名决定。已有编号冻结，新编号不能与属性、方法或专用操作冲突。读操作选 Read，可能产生 DOM 通知、脚本或子帧动作的写操作选 Write。普通属性在同文件 PROPERTIES 中登记。

[生成器](../src/rust/idl/codegen/adapter.rs) 由同一份签名生成方法长度、V8 转换表、Rust 解码器和携带实际参数的 WebOperation。在 [Dom::web_api](../src/rust/core/src/dom/web_api.rs) 中匹配 SubstringData(offset, count) 即可直接使用两个 u32；漏写分支会导致编译失败。新接收者如需跨窗口借用，须在 [Receiver 映射](../src/rust/idl/src/linker/member.rs) 和 Rust 构建器中登记所属 Realm 的模板品牌。

调用链：V8 → 通用节点适配器按声明顺序转换 → pyv8c_web_call → Rust 解码 → Runtime::dispatch_web → Dom::web_api → WebResult → WebItem 序列 → V8 值。参数按长度传递，字符串为同步借用的 UTF-16 视图。转换过程中可以重入 JS，发生异常立即停止；进入业务代码前已完成转换，Rust 锁内不执行 JS。写操作和内部 DOM 原语共用 dom_transaction，释放状态锁后再执行副作用。

返回类型同样由登记表指定。例如：

    GetAttributeNames = 139 Element ["Element"] "getAttributeNames" () -> StringArray => Read,

实现按属性顺序构造 [WebResult](../src/rust/idl/src/value.rs) 的 Array，每个元素为 String。生成的 result_type() 指定校验类型，StringArray 和 NodeArray 还逐项检查。通用 [V8 转换器](../src/cpp/web/dom/web_result.cpp) 在接收者 Realm 创建新数组或普通对象，节点通过 Wrap 复用包装器。支持嵌套值树，不表达循环对象；节点数组是快照，不是 NodeList 或 HTMLCollection。新增已有类型组合无需修改 C++ 或 ABI。

需要稳定身份的对象返回 WebResult::Native(id)，不要构造数组快照。以 Node.childNodes 和 Element/Document.children 为例，[Rust 对象表](../src/rust/core/src/dom/objects.rs) 按根节点和视图类型复用 ID，每次从当前子树读取 length、item 和 namedItem。INDEXED 登记表把特殊属性访问绑定到这些普通操作，V8 [属性适配器](../src/cpp/web/dom/property_adapter.cpp) 负责索引、枚举及不遮蔽原型的命名读取。迭代复用 IDL 安装的数组内建方法。接收者模板来自对象创建 Realm；节点参数转换拒绝非节点包装器。

普通签名支持字符串、可选字符串、变长字符串尾参、unsigned long、布尔、可选布尔、节点、可空节点和单布尔字段字典。classList 通过活视图读写 class；DOMImplementation 仅持有原始 Realm，不延长分离文档生命周期。Document.title 默认使用原生实现，可通过 web_api_overrides 显式覆盖。创建、树修改、属性底层操作、观察器登记等跨组件原语仍走紧凑 DomRequest；面向 JS 的普通属性/方法由 WebOperation/WebResult 通用协议承载。

构造器按 Rust 登记生成适配路径。事件字典、观察者的 attributeFilter 序列、Fetch 的 credentials 枚举和 AbortSignal 等原生接口由各自的 V8 适配器转换。Response.prototype.json() 与 text() 共用一次性响应体和 Promise 交付；不改变同名静态方法。涉及新类型、联合或异步资源生命周期仍需相应适配。修改登记后重新构建，不手改生成头文件或 ZIP；新增实际路由后核对计划差异及严格摘要。

普通 V8 adapter 和 Rust 业务状态的边界参见[桥接覆盖清单](WEB-API-BRIDGE-COVERAGE.md)。Rust 的字典登记生成字段顺序、布尔/枚举/序列转换和适配器选择。事件、定时器、MutationObserver 共用回调句柄工具。Response 的同步错误拒绝与异步 fetch 结算共用 Promise 生命周期工具。indexed/named handler 的安装是 V8 特有层，成员查询和活集合内容由 Rust 登记和计算。

[CharacterData](../src/rust/core/src/dom/web_api/character_data.rs) 展示 DOM 节点已有品牌上的声明式接入。Comment 构造器、Document.createComment、data 与 length 由 Rust 路由，IDL 归档继续决定对应 Realm 是否暴露这些接口。CharacterData 其余尚未登记的操作仍为普通占位。
