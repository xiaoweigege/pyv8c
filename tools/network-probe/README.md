# 网络回环验证

正式 wheel 使用根工作区锁定的 wreq。[verify_transport.py](verify_transport.py) 检查 HTTPS、代理、连接复用与隔离、超时和取消；[verify_mldsa.py](verify_mldsa.py) 检查 TLS 1.3 签名与证书链；[verify_certificate.py](verify_certificate.py) 使用[独立服务端](certificate_server.cpp)检查 RFC 8879 Brotli 证书压缩。命令及范围见[生产回环验证](../../docs/NETWORK-TLS-PRESETS.md#本地-https-互操作验证)。这些验证均不依赖本目录的 Rust 实验工程。

## 独立的 HTTP 与 WebSocket 实验

本工具验证 HTTP/HTTPS 和 WS/WSS 能否复用 wreq Client 的 TLS、代理及浏览器模拟配置。它是独立实验，不依赖 V8、PyO3 或生产 Runtime，不修改生产 workspace/Cargo.lock，不提供框架兼容回退。

实验的 Cargo.toml 和 Cargo.lock 不属于生产工作区。生产版本及验收见 [U0–U7](../../refactoring-plan/PLAN.md#u0u7-仅使用-wreq)。

## 版本与构建

锁定 wreq `6.0.0-rc.31`、wreq-util `3.0.0-rc.14`，完整依赖见本目录 Cargo.lock；原型启用 `ws`、`json`、`gzip`，底层使用 BoringSSL 和 wreq 内部的 tokio-tungstenite。Chrome149 仅用于验证配置生效；当前预设最高为 Chrome149，未修改框架环境档案，也未证明与当前 Chrome 的 TLS 指纹一致。

本机验证环境为 Windows x64/MSVC、Rust 1.97.1。构建需要 CMake、LLVM/libclang 和 Perl。脚本的路径参数可按本机安装位置调整；Perl 目录追加到 PATH，避免 Git 的 link.exe 遮蔽 MSVC 链接器。

从仓库根目录运行：

```powershell
./tools/network-probe/build.ps1 -Check
python -m pip install cryptography
python tools/network-probe/fixture.py --binary build-network/target/debug/network-probe.exe --output build-network/result.json
```

`-Check` 执行独立原型的 rustfmt 和 Clippy；Python 夹具可用 Ruff 检查。所有构建、临时证书与 JSON 证据写入忽略的 `build-network/`。Python 只充当本地测试服务器，不参与 Rust 传输路径；该验证不代表生产 Python 3.15/3.15t 包已接入网络。

## 验证方式

Python 夹具仅绑定 loopback，动态生成一天有效、只含 127.0.0.1 的证书，启动 HTTP、HTTPS 和需 Basic 认证的 HTTP 代理。代理仅允许访问本次夹具端口。Rust 用两个 Tokio 工作线程驱动客户端；Client 克隆共享原连接池，直连及代理 Client 分开配置。

- 四种协议分别验证直连和认证代理；HTTP 观察连接身份确认复用，验证二进制请求体、gzip、手动重定向及默认不自动保存 Cookie。
- WS/WSS 验证子协议、文本、二进制、服务端分片、ping/pong 和正常关闭；服务器确认显式 Origin/Cookie，检查代理凭据未泄漏到源站。
- HTTPS/WSS 拒绝未知 CA；加入本地 CA 后成功，同时保留主机名校验。缺少代理认证时 HTTP 返回 407，WS 升级失败。
- 四协议的未完成握手分别取消五次，由服务端观察断连；另验证 HTTP/WS 握手超时的错误分类和断连。
- 一运行时完成 32 个混合 HTTPS/WSS 任务。随后主动关闭任务组，验证八个挂起 HTTP 请求和四个已连接 WSS reader 被终止、排空，并由服务端确认断连。继续发请求验证执行设施仍可用。
- 进程有 45 秒内部期限和 60 秒父进程期限；JSON 保存进程退出状态、证书错误、服务器事件、二进制/锁文件摘要和夹具清理结果。服务连接未释放或服务器线程未退出均判失败。

2026-12-12，最终原型串行运行五轮均通过，证据为 `build-network/verified-1.json` 至 `verified-5.json`。每轮 24 个 WS 连接中 20 个完成正常关闭、四个 reader 在关闭任务组时断开；30 个挂起握手全部断开，退出后源站和代理连接计数均为零。

## 接入结论与限制

选型可进入 F6：页面 HTTP(S) 和 WS/WSS 统一使用 wreq；共享网络配置与执行设施，按 Profile/代理/信任配置隔离客户端。浏览器层准备 Cookie/Origin、决策逐跳重定向与安全策略，并将普通数据交付 owner。

网络服务必须显式拥有并取消在途任务；丢弃 Client 不能代替服务关闭。wreq 的请求期限适用于握手等请求阶段，已升级 WebSocket 的读写和关闭须有明确生命周期控制。原型 JoinSet 验证任务撤销可释放传输，生产接入仍须由既有操作票据触发，不能另建操作终态。

尚未验证：HTTP/2 和 RFC 8441、HTTP/3、HTTPS/SOCKS 代理、系统信任/mTLS、浏览器 Cookie/CORS/CSP/混合内容策略、背压与 bufferedAmount、完整消息边界异常、与 V8/现有票据的接线、双模式 wheel 和完整 Chrome 网络特征对照。Axum Inspector/CDP 服务端未包含在本次实验中。版本属于 RC，生产发布前还需评估稳定性、依赖许可证及版本支持范围；本实验没有吞吐收益结论。
