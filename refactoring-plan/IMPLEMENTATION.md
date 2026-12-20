# 重构实施状态

本文件记录当前正式源码及可复核的验收结果。架构边界和功能限制见[架构说明](ARCHITECTURE.md)，接口覆盖见[Web API 桥接清单](../docs/WEB-API-BRIDGE-COVERAGE.md)。

## 正式实现

- 新架构已进入根目录 [src/](../src/) 并用于正式构建；[src_old/](../src_old/) 只供参考，不参与 Cargo workspace、CMake 或 wheel 运行时。
- Rust workspace 位于仓库根目录，CMake 从 `src/CMakeLists.txt` 进入。Python 公开 API 在 `src/pyv8c/`，PyO3 扩展在 `src/rust/pyv8c/`；Rust 持有 IDL 链接、Web 能力及浏览器/网络状态，C++ 仅承担 V8 与通用桥接职责。
- Browser 可选择版本化 IDL 包；145.0.7632.162 与 154.0.8030.0 两包均能在原生绑定和 Python 运行路径加载。IDL 与普通 Environment 资产分离，Profile 使用受校验的环境覆盖。
- 有限导航闭环进入正式 wheel。Rust 管理请求策略、重定向/Cookie、文档快照及生命周期数据；C++/V8 在 owner 上安装绑定并执行脚本。此范围不代表完整 HTML、DOM、CSS/layout、Fetch 或 Worker 实现。

## 最新验收

验收使用增量目录 `build/runtime-ninja`。`tools/verify.ps1 -BuildDirectory build/runtime-ninja -Repeat 1` 最终通过：Cargo 格式检查、Clippy、workspace tests、Rust SDK 链接、原生 Realm 与 145/154 bindings 测试（3/3），以及外部 SDK 145/154 消费者测试（2/2）。一次先前的 workspace run 中两个请求测试超时；请求测试二进制单独复跑和完整 workspace 复跑均通过，未放宽断言。

从该 SDK 构建的单一 wheel 为 `pyv8c-0.1.0-cp315-abi3.abi3t-win_amd64.whl`，SHA-256 为 `bcb0abc1796d6e5c2d2b93ff207d7f46aa1d23bdf15c30632b61c0ffb21c878a`。同一 wheel 在 CPython 3.15（GIL 开启）和 3.15t（GIL 关闭）分别通过 7 项 Python API 测试；wheel 内容与安装文件哈希一致。

Chrome 对照使用本机精确版本可执行文件，并串行运行：

| IDL / Chrome | 暴露接口 | CPython 3.15 | CPython 3.15t |
| --- | ---: | --- | --- |
| 145.0.7632.162 | 896 | 通过 | 通过 |
| 154.0.8030.0 | 917 | 通过 | 通过 |

对照包括完整采样的接口反射，以及同一本地 HTTP fixture 的重定向、Cookie、HTML/DOM、脚本顺序、readyState/DOMContentLoaded/load、同步和微任务事件顺序、Blob、迭代器与几何行为。Chrome 基线与 Host 结果保存在 `build/runtime-ninja/chrome/<版本>/`；本地 fixture 匹配不等于所有 Web API 行为兼容。

当前 Native SDK source manifest 的 SHA-256 为 `5ad6407015beae0521544d0bb8148f93a62f3f87959b4c675f8dee28c714a2d2`；wheel 和双 ABI pytest 结果分别记在 `build/runtime-ninja/staging.json` 与 `build/runtime-ninja/python-verification.json`。

## 基线与剩余限制

- 当前工作分支为 `feature/rust-native-runtime`，验收时 HEAD 为 `016a018`；工作区已有且本轮产生的改动均保留，没有提交或推送。
- N0 当前基线：Chromium/IDL 为 145.0.7632.162 与 154.0.8030.0；V8 SDK 为 15.4.68；CMake 使用 Ninja 和 MSVC 14.44.35207；Python 为 CPython 3.15.0 与 3.15.0t。wheel 以 Python 3.15 的 `abi3t` ABI 构建，并在两种解释器下实测。
- 这次复用的构建目录中，CMake reconfigure 用时约 2.7 秒，Ninja 原生目标报告 `no work to do`；因此本轮未重编 V8，也未重编 C++ 目标。该记录只描述当前增量状态，不是冷构建或性能对照。
- 当前源码、SDK、wheel 和行为测试基线已记录。此前架构切换前缺少可比的完整性能基线；本轮没有运行性能对照，也不宣称吞吐、内存或启动性能提升。
- IDL 能暴露的接口远多于当前真实实现的行为。大量成员是明确的未实现占位；精确分类见桥接覆盖清单。
- N4 是有限本地闭环。线上访问结果、完整浏览器兼容、未测试接口、全部 CSS/layout、Worker、完整导航与安全模型均不在本次验收结论内。
