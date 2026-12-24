# TLS 预设与 HTTPS 验证

TLS 预设数据保存在包内的 `tls_profiles.json`，不是 Rust 代码中的 Chrome 参数常量。可以用 `Browser(tls_profiles_path=...)` 在 Browser 创建时加载自定义目录；参见[网络配置](NETWORK.md)。文件采用 `schema_version: 1`，每个 profile 包含 `metadata` 和 `tls`。Rust 会拒绝重复 JSON 键、未知字段、无效算法和冲突设置。

```json
{
  "schema_version": 1,
  "profiles": {
    "chrome154": {
      "metadata": {"browser": "Chrome", "version": "154.0.8030.0"},
      "tls": {"sigalgs": ["mldsa44", "ecdsa_secp256r1_sha256"], "grease": true}
    }
  }
}
```

自定义文件只需写想提供的 TLS 预设。未写的字段沿用 wreq 后端默认值；`transport.tls` 中显式填写的字段再覆盖该预设。

`tls_profile` 选择一组可覆盖的 TLS 默认值。省略时使用 wreq 的默认设置。预设不会随 IDL、User-Agent 或运行环境自动切换，也不代表完整的 Chrome 网络栈。

| 预设 | TLS 1.3 签名偏好 | 签名算法 GREASE | Brotli 证书压缩 |
| --- | --- | --- | --- |
| `chrome145` | 原有的 ECDSA、RSA 列表 | 关闭 | 开启 |
| `chrome154` | 优先 ML-DSA-44、65、87，保留上述列表 | 开启 | 开启 |

两种内置预设都启用一般 GREASE 和扩展随机排列，TLS 1.2 套件限于六种 ECDHE/AEAD 组合。只允许 TLS 1.2 时，预设自动省略 TLS 1.3 套件、ML-DSA 和证书压缩。预设不改变证书信任、代理、超时、请求头或 HTTP 版本。内置值可查看 [`tls_profiles.json`](../src/pyv8c/tls_profiles.json)；算法名称和字段 allowlist 仍由当前 wreq 后端能力限制。

## 使用和取消预设

```python
from pyv8c import Browser

with Browser(transport={"tls_profile": "chrome154", "tls": {"min_version": "1.2"}}) as browser:
    inherited = browser.new_profile()
    plain = browser.new_profile(transport={"tls_profile": None})
    assert plain.transport == {"tls": {"min_version": "1.2"}}

    limited = browser.new_profile(transport={"tls": {"max_version": "1.2"}})
    assert "tls13" not in limited.transport["tls"]["cipher_suites"]
    assert "certificate_compression" not in limited.transport["tls"]
    custom = browser.new_profile(transport={"tls": {"certificate_compression": []}})
    assert "certificate_compression" not in custom.transport["tls"]
    assert inherited.transport["tls"]["certificate_compression"] == ["brotli"]
    print(browser.transport_capabilities["tls_profiles"])
```

显式设置优先。列表用 `[]` 清除，标量用 `None` 恢复后端默认，`False` 表示明确关闭。切换预设不会移除从 Browser 继承的显式设置。完整规则见[继承和清除](NETWORK.md#继承和清除)。

## 独立设置 HTTPS 策略

无需选择预设。下面的示例仅指定 TLS 1.3 套件，不限制连接只能协商 TLS 1.3。若服务端只允许 TLS 1.2，仍可使用后端默认的 TLS 1.2 套件。若只允许 TLS 1.3，应另设 `min_version`。

```python
from pyv8c import Browser

with Browser(transport={"tls": {"cipher_suites": {"tls13": ["TLS_AES_128_GCM_SHA256"]}}}) as browser:
    print(browser.transport)
    print(browser.transport_capabilities["cipher_suites"])
```

所有高级字段均放在 `transport["tls"]` 下。算法名、组名和支持的扩展名以当前 wheel 的 `browser.transport_capabilities` 为准。

| 字段 | 规则 |
| --- | --- |
| `min_version`、`max_version` | `"1.2"` 或 `"1.3"`，下限不能超过上限。协议版本只在一份 TLS 配置中指定。 |
| `ca_pem` | 一个或多个完整的 PEM 证书文本，替换默认受信根集合。文件内容可用 `Path("ca.pem").read_text(encoding="ascii")` 读取。传 `None` 恢复默认受信根。证书链和主机名校验始终开启。 |
| `cipher_suites.tls12`、`cipher_suites.tls13` | 两个列表分别设置，可以只写一个。显式非空的 `tls13` 列表与 `max_version="1.2"` 冲突；先清除该列表才能降低上限。 |
| `curves`、`sigalgs` | 支持组和签名算法按列表顺序配置。非空签名列表至少要有一种可用于所选协议范围的算法。`mldsa44`、`mldsa65`、`mldsa87` 只用于 TLS 1.3 握手签名，RSA PKCS#1 握手签名只用于 TLS 1.2。 |
| `key_shares` | 需要允许 TLS 1.3。非空时必须是有效 `curves` 列表的保序子集；密钥材料由底层生成。 |
| `extension_order`、`permute_extensions` | 前者只调整已有扩展的优先顺序，不启用扩展。显式提供顺序时不再补入预设的随机排列；非空顺序与显式 `permute_extensions=True` 冲突。 |
| `grease`、`grease_sigalgs` | 分别控制一般 GREASE 和签名列表 GREASE。若关闭一般 GREASE 或将它恢复为后端默认，预设不自动启用签名 GREASE；仍可单独显式设置后者。 |
| `certificate_compression` | 支持 `["brotli"]` 和 `[]`。非空时必须允许 TLS 1.3。对端可以返回普通证书；已压缩的消息损坏或长度错误则握手失败。与 HTTP 正文压缩无关。 |

如果 Browser 显式配置了 TLS 1.3 套件、密钥共享或证书压缩，可在 Profile 层一次提交 `{"tls": {"max_version": "1.2", "cipher_suites": {"tls13": []}, "key_shares": [], "certificate_compression": []}}`。继承的协议下限和签名列表也必须允许 TLS 1.2。

当前 wreq 用同一份 `sigalgs` 配置签名及验签偏好，不能为两者单独设置不同列表。这里验证的是服务端证书链与握手签名，不包括客户端证书认证。压缩证书的解压输出最多 100 KiB，且必须与声明长度一致。普通和压缩证书使用同一套证书链与主机名校验。

## 本地 HTTPS 互操作验证

在仓库根目录运行[回环验证脚本](../tools/network-probe/verify_transport.py)。启动脚本的 Python 需安装 `cryptography`，`node` 需在 PATH 中；`--python` 指向已经安装待测 wheel 的解释器。以下示例使用两个独立环境，按本机路径替换。

```powershell
python tools/network-probe/verify_transport.py --python build/runtime-ninja/verify-315/Scripts/python.exe --output build/transport-315.json
python tools/network-probe/verify_transport.py --python build/runtime-ninja/verify-315t/Scripts/python.exe --output build/transport-315t.json
```

脚本使用临时证书和本机回环服务，检查 TLS 1.2/1.3、单独指定 TLS 1.3 套件、HTTP/2、gzip、代理隧道、连接复用与隔离，以及协议不兼容、证书不受信、主机名不符时的失败。它还检查响应停顿与持续读取的区别、操作超时和取消关闭后的连接释放。

结果中 `protocols` 与 `tls13_independent` 是服务端实际协商结果；`client_hello` 是本地服务解析到的指定测试配置。`passed: true` 只表示这些本地场景通过。特定选项是否被发送、最终使用何种协议和算法，还取决于底层实现、证书及对端能力。

另有两项专项验证，以下命令使用同一个已安装 wheel 的环境；切换 `verify-315t` 可复测自由线程模式。

```powershell
python tools/network-probe/verify_mldsa.py --python build/runtime-ninja/verify-315/Scripts/python.exe --output build/mldsa-315.json
python tools/network-probe/verify_certificate.py --python build/runtime-ninja/verify-315/Scripts/python.exe --output build/certificate-315.json
```

- [签名与证书链](../tools/network-probe/verify_mldsa.py)：需要 OpenSSL 3.5+ 命令行（可用 `--openssl` 指定）和带相应 SSL 支持的 Python 3.15。临时 CA 签发独立叶证书，服务端记录 `CertificateVerify` 所选算法，另测不受信、主机名不匹配和无共同签名算法。
- [证书压缩](../tools/network-probe/verify_certificate.py)：需要 MSVC、PowerShell、Node.js 和驱动环境的 `cryptography`。使用本地构建的 BoringSSL 缓存，可用 `--boringssl` 指定含 `include/` 和 `lib/` 的目录。临时服务端验证普通证书、压缩证书和错误消息，不进入生产 SDK。
