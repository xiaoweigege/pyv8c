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
- Rust 链接计划：[plan.rs](../src/rust/bindings/src/plan.rs)。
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

省略 idl_path 时使用随包默认版本。Profile 的 environment 覆盖环境值，不改变 Browser 的 IDL。不同 Browser 可以加载不同 IDL；IDL 计划与缓存按 Browser 配置隔离。

## 新增或更新定义包

日常开发使用已有 idls/ 归档。需要更新时先读工具说明；推荐单入口生成定义：

    python -m tools.idl.build --help
    python -m tools.idl.build

定义生成完成后，以完全匹配的 Chrome 采集 exposure，使用 tools.environment.verify 检查 IDL 与 Environment 配对，再运行绑定/反射对照。不要直接编辑正式 ZIP、手写 exposure，也不要把编译产生的临时文件当作版本归档。

## Chrome 对照与复核

先用精确版本 Chrome 为对应 IDL 归档采集本地 fixture 和完整 Window 反射基线，再用已安装本轮 wheel 的 Python 环境做 Host 对照。先采集后比较；145 与 154 分开串行运行：

    build/visit315/Scripts/python.exe tools/compare_chrome.py --idl idls/154.0.8030.0.zip --chrome build/verification/chrome154/chrome-win64/chrome.exe --output build/runtime/compare
    build/visit315/Scripts/python.exe tools/compare_chrome.py --idl idls/154.0.8030.0.zip --python build/runtime/verify-315/Scripts/python.exe --output build/runtime/compare

3.15t 对照将 Python 路径改为 build/runtime/verify-315t/Scripts/python.exe。145 需将 IDL 与 Chrome 路径分别换成 145 版本。该工具核对反射及本地 HTTP fixture 的导航、生命周期、事件、微任务、Blob、迭代和几何结果；它不是所有 Web API 的全面兼容测试。

## 重要区分

- **IDL reflection**：安装正确接口、属性、函数长度、描述符和顺序；它不代表行为已经实现。
- **Rust capability**：绑定 linker 认可的真实行为入口。缺少 capability 时应保留明确占位。
- **V8 adapter**：只为 V8 专有身份、回调、Promise 和特殊属性安装服务，不承载普通领域逻辑。
- **Environment**：Navigator、Screen、语言等运行设置；不能用来伪造某个接口存在或替代 IDL。

成员级实现状态见[桥接覆盖文档](WEB-API-BRIDGE-COVERAGE.md)。
