# 原生 ABI 与所有权

pyv8c 有公开 SDK ABI 和仅供 Engine 内部使用的桥接 ABI。ABI 是跨 DLL 边界，不是新增 Web API 的路由表；普通成员的操作槽由 Rust bindings linker 在计划中建立。

## 接口范围

| 用途 | 声明 | 规则 |
| --- | --- | --- |
| Python/Rust Host SDK | [host_abi.h](../src/abi/host_abi.h) | nr_* 导出；Host ABI 版本当前为 16。Browser/Profile/Page 与操作票据在 Rust SDK 管理。 |
| 资源提交视图 | [resource_abi.h](../src/abi/resource_abi.h) | 只传请求数据和受控 hook 回调；URL/header/body view 按声明借用。 |
| Engine 内部 C ABI | [host.h](../src/abi/host.h) | 内部版本 `0x4e520006`。脚本名与源码均以指针和长度借用，控制命令与结果在 owner 上交付。Trace 配置带模式，首次文档提交前生效。导航提交携带从发起到提交的单调耗时（纳秒）。`nr_engine_timer_wait` 返回距下个截止时间的纳秒数，`UINT64_MAX` 代表无任务。`nr_engine_timer_run` 在 owner 上最多执行一个到期任务。 |
| IDL Binding Plan | [bridge.h](../src/abi/bridge.h) | 内部计划版本 6。Window 服务调用携带非零 Realm ID，非全局接收者传 0。接口行给出延迟安装资格、内建原型及索引/具名属性模式，Service 槽按起点和数量引用只读参数表。必需参数数目和单例缓存位置独立存放。 |
| Trace 快照 | [trace.h](../src/abi/trace.h) | TraceInput、可选 TraceProperty 和键值切片只在同步记录时借用。Rust 按页持有值快照。报告和批次文本由 Rust 在本次控制调用内生成，Host 的同步 sink 复制后即释放临时缓冲。可选接口探针掩码由 Rust 记录器持有，建页后只读，关闭时释放。 |
| V8 effects | [effects.h](../src/abi/effects.h) | Rust 决定动作和定时器 ID，C++ 执行 V8 操作。 |

Rust 镜像位于 src/rust/sdk/、src/rust/host-client/、src/rust/bindings/ 等对应组件。tools/check_layout.py 审查正式源码边界和独立 crate 的依赖图；跨语言结构的 size、alignment 与关键 offset 由 C++ static_assert 和对应 Rust/ABI 编译测试锁定。

## 内存和线程

- C ABI 输入 view 只在同步调用期间借用，除非契约明确转移所有权。异步提交需要复制普通数据或取得明确所有权，不能保留调用方栈指针。
- `ServiceInput` 中的 UTF-16 由本次 C++ 调用帧持有，节点只传包装器 ID。转换可能重入 JS，不能在转换期间持有 Rust 的树借用。Rust 按计划重新校验标签与对象归属。返回文本在下次服务调用前复制到 V8，构造或抛出对象时由包装器接管句柄。
- `ServiceReply.links` 是 Rust 会话借出的 `ObjectLink` 数组，下一次服务或集合查询前由 C++ 同步消费，不跨回调保留。Rust 选择节点所属分组、集合根和同一对象关系，V8 以堆内引用实现。更新静态列表时，连续的同一列表 `Snapshot` 边构成整组替换，在所有新根保活后才发布。GC 弱回调只释放句柄，不重写待消费的边。
- `bindings_stub` 同步校验并记录占位调用。只有可构造接口返回新对象句柄，由调用方绑定到 V8 创建的实例，按普通包装器的弱回调释放。普通访问不保留参数和 JS 值。
- HostReply 数据属于产生它的 Runtime DLL。读取后必须通过 nr_reply_free() 恰好释放一次，不得用 Python、Rust 或另一个 CRT 的 allocator 释放。
- 回调参数及输出必须按长度读取，不能依赖 NUL 结尾。零长度 buffer 按结构契约处理。
- Runtime/Engine opaque pointer 必须在使用期间存活；close 后销毁，禁止与 destroy 并发访问。owner 检查不能修复悬空指针。
- JS/V8 Handle、Context、Python object 不跨线程。跨线程只交付 bytes、字符串、ID、ticket、deadline 和取消通知。
- Rust panic 或 C++ exception 不得穿过 C ABI；JS exception 和 V8 termination 在 owner 执行边界转换与传播。

## 修改 ABI 时

1. 先证明现有结构或通用计划不足，避免为单个 Web API 增加字段/函数。
2. 同步修改 C++ 声明、Rust 镜像、调用方、所有权说明、版本号和布局/行为测试。不得让两侧静默采用不同结构版本。
3. 用 python tools/check_layout.py 和受影响的 C++/Rust 测试验证；跨 DLL ownership 变化还需跑完整 tools/verify.ps1 及 wheel audit。
4. 更新本文件和调用方文档，并记录兼容性策略。当前原则是不保留未明确批准的旧 ABI fallback。

内部 ABI 不是 Python 公共 API。用户不应构造 Runtime 指针、手动调用 nr_* 或保留跨调用的借用指针。
