# 本机网络回环验证

本目录保留正式 Transport 的本机互操作验证脚本和它们使用的服务端夹具，不包含独立 Rust 网络客户端或生产依赖。验证脚本通过 `--python` 指定已安装待测 wheel 的解释器。所有服务只绑定回环地址，临时证书和结果写入 `build/`。

## 脚本

- `verify_transport.py`：HTTPS、TLS 1.2/1.3、HTTP/2、代理、连接隔离、请求超时、Fetch、XHR、Worker 和取消关闭。需要 Node.js、`cryptography` 与待测 wheel。使用 `fixture.py` 和 `transport.cjs`。
- `verify_mldsa.py`：检查实际 TLS 1.3 证书签名算法及证书链验证。需要 OpenSSL 3.5+ 和支持对应算法的 Python 3.15。
- `verify_certificate.py`：检查 RFC 8879 Brotli 证书压缩、普通证书回退和损坏消息处理。需要 MSVC、PowerShell、Node.js、`cryptography` 与本机 BoringSSL 构建缓存；C++ 服务端只用于测试。
- `client_hello.py`：TLS ClientHello 回环服务，只报告 cipher、curve、signature、key share 和扩展编号，不保留随机数或密钥交换字节。
- `fixture.py`、`transport.cjs`、`certificate_server.cpp`：上述验证脚本的本机服务端和证书辅助代码。

## 运行

在仓库根目录运行。下面示例使用独立的 3.15 与 3.15t wheel 环境：

```powershell
python tools/network-probe/verify_transport.py --python build/runtime-ninja/verify-315/Scripts/python.exe --output build/transport-315.json
python tools/network-probe/verify_transport.py --python build/runtime-ninja/verify-315t/Scripts/python.exe --output build/transport-315t.json
python tools/network-probe/verify_mldsa.py --python build/runtime-ninja/verify-315/Scripts/python.exe --output build/mldsa-315.json
python tools/network-probe/verify_certificate.py --python build/runtime-ninja/verify-315/Scripts/python.exe --output build/certificate-315.json
```

版本要求、参数和验收边界见[网络 TLS 预设文档](../../docs/NETWORK-TLS-PRESETS.md#本地-https-互操作验证)。