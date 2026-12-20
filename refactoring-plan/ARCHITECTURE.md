# pyv8c Rust-first 架构与实施边界

**状态：该架构已进入正式源码并用于构建 wheel。** 本文保留重构的设计理由、边界和验收门槛，同时标出当前实际状态。N 阶段的完整验收记录见[IMPLEMENTATION.md](IMPLEMENTATION.md)。

## 1. 决策与目标

pyv8c 采用 Rust 浏览器宿主、C++ V8 适配和 Python 外层 API。Rust 拥有 IDL 链接、浏览器状态和普通 Web API 行为；C++ 负责 V8 原语、JS 类型转换、模板、包装器和回调执行；Python 负责 Browser/Profile/Page 的公开入口、同步与异步接口、IDL/Environment 选择以及显式扩展点。

目标是让普通成员从 V8 直接经过通用 C++ 桥到 Rust，不经过 Python，也不需要为每个 Web API 增加 C++ adapter 或 ABI opcode。IDL 决定接口是否暴露及其 Web IDL 反射形状，Rust capability 决定哪种成员有真实行为。接口数量或反射完整度不能冒充功能覆盖率。

| 原有问题或现状 | 架构约束 |
| --- | --- |
| 绑定计划、V8 模板安装和领域行为曾分散在多层，并依赖固定操作号或专用适配器。 | Rust 链接器将 IDL 成员语义与能力表关联；C++ 读取计划中的通用行，不解释领域业务。普通成员增加不要求扩展公共 Host ABI。 |
| Chromium 版本的接口定义和机器环境配置容易混为一体。 | 版本化 IDL 包包含定义及 Realm exposure；BrowserEnvironment 独立保存普通环境。Browser 固定 IDL，Profile 对 Environment 作受校验的覆盖。 |
| IDL 包含大量可反射但未实现的成员。 | 默认占位留在原生绑定计划，诊断明确区分未实现、非法构造、拒绝 Promise、内建和真实 Rust 行为。不得静默伪报成功。 |
| Rust 网络或文档工作不能持有 V8 Context、JS 对象或 Python 对象。 | 请求和完成结果使用普通数据、票据、取消令牌及 owner 通知。活动 Realm 的脚本仍只在其 V8 owner 上运行。 |
| 两种 Python ABI 和底层运行时分别构建，改动容易被旧目录或旧产物误导。 | 根 Cargo workspace、CMake、wheel manifest 与 source hash 指向正式 src；发布与验证必须核对实际 SDK source manifest。 |

不把旧实现整体复制进 Rust，也不引入第二套浏览器后端作为隐藏回退。旧代码可用于对照和提取可复用行为，但进入正式实现前必须按当前所有权和调用边界重新设计。

## 2. 运行时数据流

Python 的 sync_api/async_api 进入 PyO3 扩展，再经 host-client 调用 Rust Host SDK。SDK 负责 Browser/Profile/Page、操作预算和完成票据；独立 Engine DLL 管理 V8 Platform、Isolate、Realm 和 IDL 安装。导航网络在 Rust core 处理，完成后把文档快照及脚本数据交给 owner；V8 执行脚本时 C++ bridge 转换参数和结果，并调用 Rust 绑定能力。

脚本内普通成员：V8 → C++ 通用桥 → Rust capability → C++ V8 值 → JavaScript。

宿主导航：Python → PyO3/host-client → Host SDK → Engine/owner；I/O 仅传输请求和普通数据，不在网络线程执行页面脚本。只有用户明确登记的 override、loader 或 interceptor 会进入 Python。

| 所有者 | 唯一负责的事实 |
| --- | --- |
| IDL 运行包 | 接口、继承、安装位置、属性顺序与描述符、签名及 Realm exposure；不包含函数指针或进程内运行时槽号。 |
| Rust Web 能力 | 已实现成员的签名、类型化参数、值对象、结果和领域行为。值对象不依赖 Page 或 V8。 |
| Rust core/SDK | Profile 网络状态、导航请求、Cookie、文档数据、操作生命周期、取消与等待协调。 |
| C++ Engine/bridge | V8 初始化、Context/Isolate、函数模板、JS 转换、原生 wrapper 身份、回调调用和异常/终止衔接。 |
| Python 外层 | 用户可见 API、同步/异步包装、离线配置工具及显式 Python 扩展回调。 |

## 3. IDL 链接与普通成员契约

离线 IDL 工具提取 Chromium Web IDL 并生成版本化定义包。环境采集器按同版本 Chrome 生成 Window、DedicatedWorker 等 Realm exposure；普通 Environment JSON 独立存放。Rust IDL crate 校验归档并解析定义，Rust bindings linker 再用目标 Realm 的定义和 web capability 清单建立只读计划。

计划保留接口顺序、父类先后、成员位置、属性标志、函数长度、constructor、alias、Symbol 名和调用槽。调用槽属于某个链接计划，不写入 IDL 包，也不进入公开 Host ABI。Rust 链接器会因歧义、签名不兼容或不可信 capability 失败，不把冲突降级成静默占位。

普通成员接入分成三步：Rust web 模块声明可执行能力与类型化实现；IDL 包提供 exposure 和 Web IDL 签名；linker 将二者按接口、成员键、安装位置及动作关联。C++ 使用统一安装器和调用入口执行计划。当前能力表仍有手写领域登记；声明式宏和更短的单文件开发流程属于后续收敛方向，不能当作已完全实现。

行为类别必须分开：

- IDL 暴露但尚无 Rust 行为：安装正确反射形状，调用时返回明确的未实现结果。
- Web IDL 明确禁止构造：使用非法构造行为，不伪装成普通未实现方法。
- Promise API 目前没有行为：按登记的拒绝占位处理，不假造已完成值。
- V8 内建、环境固定值、Window 全局引用和 alias：分别标注，不重复计算为 Rust 行为。
- 有 Rust capability 的成员：仍须通过类型转换、接收者、异常、跨 Realm 及具体语义测试，登记本身不等于 Chrome 兼容。

## 4. C++/Rust 桥接边界

C++ 不保存另一套 DOM、网络或文档生命周期业务状态。它需要保留 V8 专属能力：Isolate/Context 访问、FunctionTemplate/对象模板安装、JS 值转换、V8 原生对象 wrapper、跨 Realm Context 选择、函数回调与 Promise resolver 句柄，以及 JS 异常和终止的交接。

Rust 决定接口及动作如何链接、接收者品牌许可、当前操作是否仍有效、是否排队或取消、资源归属和跨组件状态推进。C++ 收到结构化计划或动作后做 V8 操作，不另行决定浏览器业务结果。对必须同步执行的 JS 回调，先由 Rust 选定动作并释放可变借用/锁，再由 C++ 在当前 owner 调用 V8，最后将结果和异常交回 Rust。

跨 DLL 结构必须明确字段宽度、对齐、版本、借用时间和内存释放方。公开 HostReply 由 runtime DLL 分配且只能经 nr_reply_free 释放；私有 engine/binding 视图仅在桥接调用期借用。Rust panic、C++ exception、JS exception 和 V8 termination 均不得越过 C ABI。

包装器保存不透明原生身份，不让跨线程传递活 JS 值。包装器表使用稳定对象 ID 与弱引用回收；Realm 退役、文档替换、主动取消和最终释放是不同状态。已关闭 Realm 的迟到结果只做释放，不能再次调用脚本。结构化网络结果允许普通字节/字符串复制，不能复制出第二份可变浏览器状态。

## 5. 代码布局与依赖方向

正式源码位于 src/。Rust workspace 分为 idl、web、bindings、core、host-client、sdk、pyv8c 和 web-macros；C++ 分为 embedder、runtime、bridge。公共/私有边界头在 src/abi，Python API 在 src/pyv8c，离线 IDL 与 Environment 工具在 tools/idl 和 tools/environment。

Rust 依赖方向以 idl/web 为基础：bindings 使用 idl 与 web；core 提供网络和文档服务并使用 web；SDK/host-client 连接 public host contract 与运行时；PyO3 位于外层。web 不依赖 V8、Python、网络或执行组。Rust 已实现能力不应反向调用 Python。C++ 只作为运行库中的 V8 引擎适配，不把 V8 句柄导出成 SDK ABI。

根 Cargo.toml 和 CMakeLists.txt 是唯一正式 workspace/构建入口。src_old 是只读历史实现，不参加正式 wheel 和 DLL。idls/ 与 envs/ 是可随版本选择的运行资产，不由当前 Chromium 源码树或临时构建目录隐式替换。

## 6. N0–N4 分批重构与门槛

| 阶段 | 交付与硬门槛 | 失败时的处理 |
| --- | --- | --- |
| N0：冻结基线与边界 | 记录当前分支、工作区、公开 API、Chromium/IDL/V8/Python/MSVC 版本、运行包和增量构建基线。保留 evaluate、Realm 创建、双 Profile 隔离与关闭行为。不得重置或覆盖已有工作区修改。 | 基线不可信时只修复/记录，不用它声称性能提升或兼容性。 |
| N1：独立 Realm 与真实 IDL | 以真实 145/154 运行包建立独立 V8 Context 和 Window surface；验证继承、constructor/prototype、属性描述符、成员顺序、占位调用、globalThis 身份及版本隔离。无效包必须拒绝。 | 链接仍依赖旧 IDL 构建脚本或旧 Web dispatcher 时，先切断依赖，不扩大 API 面。 |
| N2：普通 Rust 能力切片 | 选 DOMRect/DOMPoint 等不依赖 DOM 和网络的值对象，证明 interface/constructor/static/get/set/dictionary 参数通过同一 Rust 链接与 C++ 通用安装/调用。两版本签名冲突必须显式报告。 | 为普通成员继续增加专用 C++ adapter 或公共操作号则说明协议未成立，停止复制更多成员。 |
| N3：回调、对象与执行边界 | 验证事件回调/重入、Promise 结算、原生对象身份、集合或回调句柄的创建释放；覆盖 Realm 关闭、超时、取消、迟到结果和异常。跨线程只传数据及票据，脚本始终在所属 owner 执行。 | 有句柄泄漏、跨 Realm 身份错误或取消后脚本执行时，不进入导航扩展。 |
| N4：有限导航与单次切换 | 建立本地 HTTP fixture 的主文档闭环，覆盖重定向/Cookie、基础 HTML 树、内联与外部经典脚本、ready/load 生命周期、导航取消、关闭和迟到回复。Browser → Profile → Page → goto → evaluate 可用；3.15/3.15t wheel 验收。应以匹配 Chromium 145/154 Chrome 分别对照反射和同一导航 fixture。 | 受匹配 Chrome 缺失限制时，清晰标为未验证；不拿其它 Chrome 版本代替。没有通过本地生命周期与双 ABI 验收不得宣称 N4 完成。 |

N0–N4 的设计是逐步隔离、验证并进入正式入口，不要求在切换前迁回完整旧 DOM。当前生产入口已切换；N1–N4 的原生、wheel 和本地导航验收已完成。精确 Chrome 145/154 均已对各自 IDL 包完成基线采集，并在 Python 3.15 与 3.15t 下与同一本地导航 fixture 对照通过。N0 的当前源码、SDK 和 wheel 基线已归档；历史切换前性能基线没有可靠记录，不据此声称性能提升。详见 IMPLEMENTATION.md。

## 7. 验收、性能与停止条件

开发阶段优先跑受影响 Rust crate、bindings 链接用例和目标 C++ V8 集成测试；wheel/发布门槛再跑 CMake/CTest、Rust Clippy/tests、Python 3.15 与 3.15t wheel 行为。Chrome 对照需匹配 IDL 版本并串行运行。缺少指定版本浏览器时，保留该限制，不将较新版本 spot-check 记为对应版本对照。

行为验收要覆盖原型与描述符、方法身份、正确 receiver、constructor/static/instance 分层、Web IDL 参数和异常、跨 Realm wrapper 身份、关闭/导航后迟到回调、Profile 隔离。N4 另覆盖重定向、Cookie、脚本执行顺序、readyState、DOMContentLoaded/load、取消和关闭。

性能按同机成对测量，重点看短 evaluate 的中位/P99、Realm 创建、热点属性调用、网络并发、关闭时资源回收。初期不承诺吞吐提升；性能结果不得用放宽断言、扩大排除或修改基线掩盖回退。

如果普通页面成员仍必须经过 Python、每个普通成员仍要新增集中 opcode、Rust web 引入整个 Runtime 才能实现值行为，或已切换目录仍隐式链接 src_old，则架构目标尚未达到。若业务逻辑落进 C++ 分支，应优先迁回 Rust 再扩大功能。功能数量不能替代依赖边界和资源生命周期验收。
