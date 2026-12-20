# Web API 桥接覆盖清单

本表记录原生 Web API 成员从 V8 到 Rust 的执行入口。它不是整个 IDL 的实现率：IDL 中大量成员仍是默认占位、环境固定值或尚未实现。每次新增路由后，应同时更新本表和 `docs/IDL.md`。

## 通用 Rust dispatcher

其中 33 个成员已采用[单文件声明](IDL.md#普通-dom-方法的登记)，包括 20 个属性和 13 个方法。三个可写属性各有独立 setter，共 36 个操作。另有 Comment 构造器及其创建能力由 Rust 绑定计划登记。其余通用成员仍分开登记和实现。

| 模块 | 属性 | 方法 |
| --- | --- | --- |
| [Node](../src/rust/core/src/dom/web_api/node.rs) | nodeType、ownerDocument、parentNode、firstChild、lastChild、isConnected、parentElement、nextSibling、previousSibling、nodeName、textContent（读） | contains、hasChildNodes、isSameNode、compareDocumentPosition、isEqualNode |
| [Element](../src/rust/core/src/dom/web_api/element.rs) | localName、tagName、id（读写）、className（读写） | getAttribute、hasAttribute、hasAttributes、getAttributeNames、setAttribute、removeAttribute、toggleAttribute |
| Document | body、head、URL、readyState、currentScript、documentURI、documentElement | createElement、createTextNode、getElementById、querySelector（行为仍在集中表） |
| [Response](../src/rust/core/src/dom/web_api/response.rs) | status、url、bodyUsed | — |
| [CharacterData](../src/rust/core/src/dom/web_api/character_data.rs) | data（读写）、length | Document.createComment | Comment 构造器由 Rust 链接计划接入既有 Comment 接口，其他未登记成员仍为占位 |

普通同步成员使用一套路径：IDL 登记生成 BindingOp、参数签名和结果类型；C++ 通用入口只做 Web IDL/V8 参数转换并调用 `pyv8c_web_call`；Rust 解码为 `WebOperation`，由 Runtime/领域状态执行，返回 `WebResult`；C++ 将类型化结果物化为 V8 值。新增现有类型组合不需要新增 C++ adapter 或 ABI 字段。

| 成员范围 | 当前路由 | 备注 |
| --- | --- | --- |
| Node 常用关系及状态 | `nodeType`、`nodeName`、`ownerDocument`、`parentNode`、首末子节点、兄弟节点、`isConnected`、`textContent`、`contains`、`hasChildNodes`、`getRootNode`、节点比较 | NodeProperty 专用 adapter 已删除；返回节点通过对象注册表复用包装器 |
| Element 普通及反射属性 | `id`、`className`、`title`、`lang`、`localName`、`tagName`，以及已有 Element 方法 | 反射读写由 Rust 处理；C++ 不构造反射型 DomRequest |
| Text/CharacterData | 文本内容、脚本文本成员、`substringData` | 独立 Text adapter 已删除；脚本文本写入仍由 Rust 发出脚本调度副作用 |
| 简单 Document 状态与成员 | `body`、`head`、`documentElement`、`URL`、`documentURI`、`readyState`、`currentScript`、`title`、`dir` 及已接入方法 | `defaultView`、`implementation` 等需稳定对象身份的成员保留原生对象路径 |
| 其他普通成员 | 构建器合并领域声明与集中登记的签名，生成统一的操作表 | 数组和普通对象快照不代表活 DOM 对象 |

本轮将 Comment/CharacterData 作为 Rust-only 路由切片，验证已有 DOM 能力如何注册为可运行 API。`Node.textContent` 的 getter 已走通用 dispatcher，但 setter 仍未实现；需要完整支持时，应在 Rust 中实现节点子树替换及 MutationObserver/脚本副作用，再添加 IDL setter 签名。

## 专用 V8 adapter

下列成员确有 V8 身份、回调、异步交付或特殊属性行为，继续使用专用入口：

| Adapter | 保留原因与典型范围 |
| --- | --- |
| Frame/Window | `contentWindow`、`contentDocument`、WindowProxy、跨源策略与文档替换身份 |
| Event | Event 构造、监听器回调、`dispatchEvent()`、`queueMicrotask()` 与 Promise/微任务边界 |
| Timer/Performance | timer 回调句柄、取消票据、时间基准与 V8 执行机会 |
| Observer | MutationObserver 回调身份、批量记录和微任务交付 |
| Resource/Fetch | Fetch 交付、AbortSignal 和 Response 的 text()、json() 等 Promise 操作 |
| Native object properties | NodeList、HTMLCollection、DOMTokenList 等需要跨访问稳定身份或活集合语义的对象；C++ `ObjectRegistry` 的 Wrap/Unwrap 显式区分 Node 与 Native |

专用 adapter 应只负责 V8 类型转换、对象身份和回调接合；浏览器状态、验证决策、任务顺序和生命周期归 Rust。若新增普通同步值操作仍需修改 C++ 分支或扩展 DomRequest，应先检查是否可以表达为 BindingOp + WebOperation + WebResult。

## 本轮移除的旧路径

- 移除 Response 私有指针、三个 getter 的 C++ 分支和对应 ABI。Response 与 DOM 视图共用 ID、包装器缓存、弱回调和关闭释放机制。

- 移除 `AdapterKind::NodeProperty` 与 `AdapterKind::Text` 及对应 C++ 入口。
- 删除 DomOperation 中面向 JS 的节点属性读取、文本读取/写入、readyState 和 currentScript 分支。
- 删除反射属性表到 DomRequest 的旁路；普通反射属性现在和其他属性共用生成路由。
- 保留 DomRequest 作为 Rust 内部跨组件原语协议，不把它用于新增的普通 JS Web API。

## 验证

集成测试 `tests/cpp/test_dom.cpp` 覆盖通用属性读写、节点关系、简单 Document 返回值、对象包装器身份及 MutationObserver 副作用。Rust 单元测试覆盖 WebOperation 解码及领域行为。增量验证命令：

```powershell
pwsh -NoProfile -Command '& ./tools/verify-incremental.ps1 -BuildDirectory build/verification -RustPackage @(''pyv8c-core'',''pyv8c-idl'') -CTestName embedded_v8_calls_rust'
```


## B3–B8 验证摘要

B3–B7 将字典字段、异常转换、V8 callback lease、Promise 生命周期、indexed/named 路由和 adapter 分类收敛到生成表。V8 专有对象、回调调用和属性拦截仍需 C++ adapter。没有增加固定布局 ABI 字段。

B8 的 Comment/CharacterData 可执行切片位于 [character_data.rs](../src/rust/core/src/dom/web_api/character_data.rs)。Comment 构造、Document.createComment、CharacterData.data/length 由 Rust 登记与实现，V8 构造和模板安装由类型化 binding plan 驱动。其他 CharacterData 成员仍占位。data 写入当前没有生成 MutationObserver characterData record，不能称为完整接口实现。

145/154 的 Chrome 事件、Comment、Element 属性方法 fixture 以及完整 Window surface 对照通过。Python 3.15/3.15t 各 74 tests + 13 subtests 通过。增量生产 SDK 验收的 CTest 6/6、Rust core 100 项和 IDL 11 项通过。B2 基线与本轮在同一 test-runtime 类型上测得 evaluate 中位数相同，P95 接近。页面创建和内存差异在该单机样本内很小，未据此宣称性能收益。详细数字见 [PLAN.md](../refactoring-plan/PLAN.md)。
