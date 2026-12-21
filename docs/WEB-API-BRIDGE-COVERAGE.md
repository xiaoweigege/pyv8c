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

| IDL | 接口 | `rust_service` | `rust_effect` | 普通未实现 | Promise 占位 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 145.0.7632.162 | 896 | 191 | 37 | 8142 | 407 |
| 154.0.8030.0 | 917 | 191 | 37 | 8473 | 407 |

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

W0 的节点比较、根查询、属性切换与 DOMException 继续保留。新增行为仅覆盖普通 light DOM、基本命名空间和同一 Isolate 的跨文档操作。自定义元素升级、Shadow DOM、动态脚本加载及 MutationObserver 不计入本批。验证入口见[建设计划](../refactoring-plan/PLAN.md)、[Chrome 同页对照](../tools/compare_chrome.py)及[双 Realm 与 GC 测试](../src/tests/bindings.cpp)。

## 变更时如何更新

新增成员后记录：IDL exposure 与签名、Rust capability 或 V8 adapter 的必要性、未实现范围、对应行为测试及 Chrome 对照版本。若仍只是反射占位，必须明确写“未实现”；若功能只在某个子集有效，写清输入和生命周期限制。Chrome 反射一致不能替代返回值/异常/跨 Realm/关闭行为验证。
