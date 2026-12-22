# IDL 定义、加载与绑定

IDL 包独立描述 Chromium 版本的接口表面，Environment 文件描述普通浏览器环境。运行时不会隐式读取 Chromium checkout；Browser 在构造时选择 IDL 包，之后该 Browser 使用同一份包。

## 运行链

    idls/<version>.zip
      manifest.json + definitions.json + exposure.json
                   │
                   ▼
    Rust IDL loader ── 校验版本、摘要、结构和 exposure
                   │
                   ├── Environment + Rust Web capabilities
                   ▼
    Rust bindings linker ── 生成只读 Realm Binding Plan
                   │
                   ▼
    C++ 通用 V8 installer ── 模板、描述符、原型、globalThis
                   │
                   ▼
    JavaScript 调用 ── C++ 转换 ── Rust capability

主要实现位置：

- IDL 归档校验：[archive.rs](../src/rust/idl/src/archive.rs)；标准定义与签名：[definition.rs](../src/rust/idl/src/definition.rs)。
- Rust [链接计划](../src/rust/bindings/src/plan.rs)按启动依赖决定安装时机。全局对象及祖先、特殊布局和要捕获的内建函数在脚本之前安装。普通接口首次访问构造器或首次包装实例时，由 [EnsureBrand](../src/cpp/bridge/installer.cpp) 在目标 Realm 补齐继承链。脚本删除或遮蔽全局名称不会改变内部品牌。
- 普通 DOM 成员从 [Rust 签名](../src/rust/web/src/tree.rs) 出发，由[参数链接器](../src/rust/bindings/src/plan/parameters.rs)核对 IDL 类型、必选项、重载与默认值。未匹配或存在歧义就拒绝构建计划。已支持的类型见 [service.rs](../src/rust/web/src/service.rs)。
- 调用时，[V8 适配器](../src/cpp/bridge/service.cpp)先验证接收者和最少实参，再按顺序读取参数。[Rust 会话](../src/rust/bindings/src/service.rs)解析句柄，调用领域实现。转换错误保留 JS 原异常，领域错误可返回 [DOMException](../src/rust/web/src/exception.rs)，由当前方法所属 Realm 包装并抛出。
- 节点和集合通过统一对象句柄返回。`NodeList`、`HTMLCollection` 的特殊属性模式在链接时确定，V8 [索引与具名拦截器](../src/cpp/bridge/indexed.cpp)与深度 Trace 共用入口，[Rust 集合桥](../src/rust/bindings/src/service/indexed.rs)调用与 `item`、`namedItem` 相同的查询逻辑。版本差异由 [DomRules](../src/rust/web/src/tree.rs) 选择，与 Profile 环境无关。
- [样式服务](../src/rust/web/src/tree/style/view.rs)按 IDL 验证 Element 品牌、可空参数、默认值和 PutForwards 写入。链接器识别具名拦截器，普通 JS 属性不强制字符串化。样式属性、索引、规则及矩形列表复用[通用 V8 拦截器](../src/cpp/bridge/indexed.cpp)；属性名映射、只读错误、版本差异和实际业务均留在 Rust。
- [事件和观察者](../src/rust/bindings/src/plan/effects.rs)在链接时核对选项字典，按基类到子类、同层字段名字序生成转换表。V8 按表读取，Rust 决定如何使用这些值。回调、JS 对象引用和序列按类型转换，不在 C++ 维护另一份字段名表。
- [数据对象](../src/rust/bindings/src/data.rs)将可信签名链接为共享的参数表，按需组合序列、记录、字典、联合、字节视图与写回描述。Rust 保留分组并在整个序列转换后校验参数对。V8 负责 Web IDL 转换、包装器、迭代回调和对象图序列化。URL、二进制内容及编解码状态由 Rust 持有。
- C++ 通用 V8 安装和绑定调用：src/cpp/bridge/；计划只在借用期间使用。
- 离线构建工具：[tools/idl/README.md](../tools/idl/README.md)。
- 同版本 Chrome 环境采集：[tools/environment/README.md](../tools/environment/README.md)。

当前仓库有 145.0.7632.162 和 154.0.8030.0 两份运行包。ZIP 当前包含 manifest.json、definitions.json、exposure.json。定义包可以离线从 Chromium Web IDL 生成；exposure.json 的采集需要对应版本 Chrome。生成完整定义不依赖 env.json；普通环境配置在 envs/<版本>.json。

## 选择版本

    from pyv8c.sync_api import Browser

    with Browser(idl_path=r"idls/145.0.7632.162.zip") as browser:
        profile = browser.new_profile()
        page = profile.new_page()
        print(page.evaluate("globalThis === window"))

省略 idl_path 时使用随包默认版本。Profile 的 environment 覆盖环境值，不改变 Browser 的 IDL。不同 Browser 可以加载不同 IDL；相同输入的只读计划可共享，V8 对象和动态覆盖不在计划中共享。

[覆盖目录](../src/rust/bindings/src/overrides.rs)与运行时使用相同的准入规则。`profile.web_api_overrides.configure()` 先验证整批输入，再合并环境值。环境覆盖沿用真实的原生读取路径，例如同一 Navigator 返回同一个冻结的 `languages` 数组。非环境覆盖不会重建网络会话；只有 User-Agent 或 Accept-Language 改变时才更新会话。

## 新增或更新定义包

日常开发使用已有 idls/ 归档。需要更新时先读工具说明；推荐单入口生成定义：

    python -m tools.idl.build --help
    python -m tools.idl.build

定义生成完成后，以完全匹配的 Chrome 采集 exposure，使用 tools.environment.verify 检查 IDL 与 Environment 配对，再运行绑定/反射对照。不要直接编辑正式 ZIP、手写 exposure，也不要把编译产生的临时文件当作版本归档。

## 未实现成员

只有已经安装且没有原生实现、也没有显式覆盖的 IDL 调用才进入占位。没有暴露的名称仍按 JS 普通属性查找规则处理。读取方法本身、检查属性存在性或枚举原型不会触发占位方法。

| 调用 | 页面能观察到的结果 |
|---|---|
| 普通方法、getter | 返回 JS 的 `undefined`，不转换实参、不调用传入的回调。 |
| setter | 不写入状态；赋值表达式仍返回右值。 |
| IDL 声明返回 Promise 的成员 | 返回方法所在 Realm 的 Promise，兑现值为 `undefined`，后续 `.then()` 正常排入微任务队列。兑现不表示已完成真实操作。 |
| 允许 `new` 的未实现构造器 | 保留 V8 创建的空实例和原型链。可用显式覆盖补充成员；继承 EventTarget 的实例可使用已有的监听器机制。 |

[分派入口](../src/cpp/bridge/bindings.cpp)优先处理显式覆盖。是否返回 Promise 来自成员的 IDL 契约，不随占位、原生实现和显式覆盖的切换改变。[Rust 会话](../src/rust/bindings/src/call.rs)在接收者合法后计数，每页、每个调用槽首次命中向进程标准错误流写一条提醒，例如 `[pyv8c] WARNING: Document.createRange.method is not implemented`。getter 和 setter 分开计数。提醒不包含实参，不要求开启 Trace，也不会进入页面的 console 或 Python 回调。

```python
from pyv8c import Browser

with Browser() as browser:
    profile = browser.new_profile()
    page = profile.new_page()
    print(page.evaluate("document.createRange(); document.createRange() === undefined"))  # true
    print(profile.web_api_overrides.diagnostics(reset=True))  # {'Document.createRange.method': 2}
```

`diagnostics()` 汇总该 Profile 仍活跃的页面。导航替换文档不会清空该页计数；`reset=True` 返回当前统计并清空，下一次命中会再次提醒。需要定位脚本和调用顺序时使用 [Trace](TRACE.md)。

非法构造、错误接收者、真实 API 抛出的异常、显式回调失败和执行终止不适用此策略。若脚本要求返回对象或依赖异步回调完成，空值仍可能引起后续 TypeError 或等待，可通过 `profile.web_api_overrides` 补充该成员，或按实际需求实现 Rust 能力。

## Chrome 对照与复核

先用精确版本 Chrome 为对应 IDL 归档采集本地 fixture 和完整 Window 反射基线，再用已安装本轮 wheel 的 Python 环境做 Host 对照。先采集后比较；145 与 154 分开串行运行：

    build/visit315/Scripts/python.exe tools/compare_chrome.py --idl idls/154.0.8030.0.zip --chrome build/verification/chrome154/chrome-win64/chrome.exe --output build/runtime-ninja/compare
    build/visit315/Scripts/python.exe tools/compare_chrome.py --idl idls/154.0.8030.0.zip --python build/runtime-ninja/verify-315/Scripts/python.exe --output build/runtime-ninja/compare

3.15t 对照将 Python 路径改为 build/runtime-ninja/verify-315t/Scripts/python.exe。145 需将 IDL 与 Chrome 路径分别换成 145 版本。该工具核对反射及本地 HTTP fixture 的分段建树、经典脚本顺序、iframe 导航和跨源限制、生命周期、节点变更与收养、选择器及集合、事件、微任务、URL、Blob/File、编解码、结构化克隆、迭代、几何、Fetch、异步 XHR、取消和跨源响应过滤结果；它不是所有 Web API 的全面兼容测试。

## 重要区分

- **IDL reflection**：安装正确接口、属性、函数长度、描述符和顺序；它不代表行为已经实现。
- **Rust capability**：绑定 linker 认可的真实行为入口。缺少 capability 时应保留明确占位。
- **V8 adapter**：只为 V8 专有身份、回调、Promise 和特殊属性安装服务，不承载普通领域逻辑。
- **Environment**：Navigator、Screen、语言等运行设置；不能用来伪造某个接口存在或替代 IDL。

成员级实现状态见[桥接覆盖文档](WEB-API-BRIDGE-COVERAGE.md)。
