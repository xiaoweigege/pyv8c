# 原生 ABI 与所有权

pyv8c 有公开 SDK ABI 和仅供 Engine 内部使用的桥接 ABI。ABI 是跨 DLL 边界，不是新增 Web API 的路由表；普通成员的操作槽由 Rust bindings linker 在计划中建立。

## 接口范围

| 用途 | 声明 | 规则 |
| --- | --- | --- |
| Python/Rust Host SDK | [host_abi.h](../src/abi/host_abi.h) | nr_* 导出；Host ABI 版本当前为 16。Browser/Profile/Page 与操作票据在 Rust SDK 管理。 |
| 资源提交视图 | [resource_abi.h](../src/abi/resource_abi.h) | 只传请求数据和受控 hook 回调；URL/header/body view 按声明借用。 |
| Engine 内部 C ABI | [host.h](../src/abi/host.h) | 内部版本 `0x4e520005`。脚本名与源码均以指针和长度借用，控制命令与结果在 owner 上交付。Trace 配置带模式，首次文档提交前生效。 |
| IDL Binding Plan | [bridge.h](../src/abi/bridge.h) | 内部计划版本 2，接口行包含 Rust 确定的延迟安装资格。只读接口/成员/route 计划以及类型化结果，不定义每个 Web API 的 ABI opcode。 |
| Trace 快照 | [trace.h](../src/abi/trace.h) | TraceInput、可选 TraceProperty 和键值切片只在同步记录时借用。Rust 按页持有值快照。报告和批次文本由 Rust 在本次控制调用内生成，Host 的同步 sink 复制后即释放临时缓冲。可选接口探针掩码由 Rust 记录器持有，建页后只读，关闭时释放。 |
| V8 effects | [effects.h](../src/abi/effects.h) | Rust 选择 effect/action；C++ 把动作映射为 V8 执行。 |

Rust 镜像位于 src/rust/sdk/、src/rust/host-client/、src/rust/bindings/ 等对应组件。tools/check_layout.py 审查正式源码边界和独立 crate 的依赖图；跨语言结构的 size、alignment 与关键 offset 由 C++ static_assert 和对应 Rust/ABI 编译测试锁定。

## 内存和线程

- C ABI 输入 view 只在同步调用期间借用，除非契约明确转移所有权。异步提交需要复制普通数据或取得明确所有权，不能保留调用方栈指针。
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
