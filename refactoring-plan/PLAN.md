# 运行时架构收敛

基线：`d13789d`。遵守 [架构边界](../AGENTS.md) 和 [开发规范](../docs/DEVELOPMENT.md)。保留 Python 外观、Rust owner 和操作票据、不可变 IDL 计划、V8 适配层、独立日志进程。以减少实际重复、明确所有权和减少新增 API 的修改点为准，不引入动态注册、通用生命周期框架或新的线程模型。

| 批次 | 改动和验收 | 状态 |
|---|---|---|
| A1 关闭 | Python 明确区分 OPEN/CLOSING/CLOSED，跨层释放在锁外进行；失败保留子对象以便重试，并发 close 串行化。SDK 原操作票据和 join 机制保持不变。 | 完成 |
| A2 执行 | 提取 owner/execution.rs 与 owner/navigation.rs，共用带 unwind 恢复的操作进入/退出；OperationId 作为内部新类型，公开整数边界不变。 | 完成 |
| A3 登记 | plan/registration.rs 同时生成 V8 Slot 与 Rust Call，Call 集中保存 action、目标和静态接收者信息，领域的参数转换及执行路径仍各自保留。 | 完成 |
| A4 类型 | 移除按 slot 平行对齐的 action/functions/domains/static_slots 集合，增加构建不变量；仅将操作票据在 Rust 内部类型化。ABI 布局和 Binding Plan 版本未变。 | 完成 |
| A5 文档 | Phase::Parsing 持有 parser，增加 Completing 状态；具名转换集中维护 parser、通知和取消的不变量，Load/Finish 再检查当前阶段。 | 完成 |
| A6 诊断 | 新 diagnostics Reporter 给 ABI 输入、过期身份、返回契约和 unwind 分类；receiver 的 Web IDL TypeError 仍走原路径，ABI 结果和异常模型不变。 | 完成 |
| A7 V8 资源 | State::ClearRealmHandles 与 ReleaseWrapper 收拢 Context 回调根和弱包装器释放；Realm 退役先由 Rust 决策、观察者释放后再清 V8 handle。无新增 ABI。 | 完成 |
| A8 日志 | ipc/protocol.rs、publisher.rs、writer.rs 按职责拆分，共享序号和普通追加文件语义不变；同步删除实施记录中遗留的索引、校验和恢复说明。 | 完成 |

## 验收方式

按风险补充核心回归，用 `build/runtime-ninja` 做定向增量及完整 SDK 构建。对同一 wheel 运行 Python 3.15、3.15t 全量与打包审计，串行对照 Chrome 145/154 的原型及本地页面行为。保留原有测试时限与断言，单独记录差异。


## A1–A8 实施与验收结果

- **关闭与 owner**：Python 子对象关闭前释放 Browser/Profile 状态锁，失败对象继续保留以便重试。回归覆盖 child close 首次失败、再次关闭成功、同时发起 close，以及 Trace 建页与 Browser 关闭的锁序竞态。Owner 统一设置活动操作票据、捕获执行退出、撤销票据并重置 V8 termination；导航提交使用同一执行入口。
- **绑定计划**：Rust 每个实际槽位创建一个 Call，调用方从 Call 读取 action、native capability、领域 target 与 static 接收者属性。原始 Slot 和 C++/Rust ABI 的尺寸、版本、安装顺序均未调整。
- **文档阶段**：parser 被收进 Parsing 状态，Completion 只可从 Completing 正常结束；取消清理待执行资源并清除成功通知。已有导航、脚本顺序、子页面和关闭回归均通过。
- **错误与句柄**：Reporter 仅对进入 ABI 的错误结果记录内部类别，普通 receiver 错误依旧由 Web IDL 转换返回 JS 异常。Context 和包装器仅由 owner 所在 Isolate 线程访问，释放顺序沿用现有 V8 GC 和 Realm 退役机制。
- **日志**：拆为共享结构/OS handle、发布/背压、sidecar 消费三部分，日志编码、发布顺序、普通文件格式及故障范围保持不变。移除重构计划中的旧索引、CRC 和日志恢复描述。

使用 build/runtime-ninja 完成完整 SDK/wheel 验收：Rust workspace 35 个测试通过，C++ realm 与 Chrome 145/154 bindings 3 组通过，SDK Chrome 145/154 2 组通过。Python 3.15 与 3.15t 使用同一 wheel，各 37 项全部通过；PyO3、wheel 内容和 210 个 Rust 文件布局检查通过。Chrome 145（896 个接口）和 154（917 个接口）对照均覆盖 basic/deep 两种本地 fixture 与两种 Python ABI，全部匹配。未进行页面吞吐基准，因本轮重构目标是结构和生命周期，不据此宣称性能提升。

关键产物：build/runtime-ninja/architecture-final.log、build/runtime-ninja/python-verification.json、build/architecture/ Chrome 对照结果。最终 wheel SHA-256 为 61847ea5aae7a37065749eeea3aff6e3e049da94b6781ea053b2b01e4b24ddfa。当前分支保留为未提交工作区修改。
