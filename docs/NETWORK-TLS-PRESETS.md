# TLS 预设与 HTTPS 验证

TLS 预设数据保存在包内的 `tls_profiles.json`，不是 Rust 代码中的 Chrome 参数常量。可以用 `Browser(tls_profiles_path=...)` 在 Browser 创建时加载自定义目录；参见[网络配置](NETWORK.md)。文件采用 `schema_version: 1`，每个 profile 包含 `metadata` 和 `tls`。Rust 会拒绝重复 JSON 键、未知字段、无效算法和冲突设置。

```json
{
  "schema_version": 1,
  "profiles": {
    "local": {
      "metadata": {"browser": "Local", "version": "1"},
      "trust_anchors_scope": "independent",
      "tls": {
        "cipher_suites": {
          "tls12": ["TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384", "ECDHE-RSA-AES128-GCM-SHA256"],
          "tls13": ["TLS_AES_128_GCM_SHA256", "TLS_AES_256_GCM_SHA384"]
        },
        "trust_anchors": ["0102", "abcd"],
        "alpn_protocols": ["h2", "http/1.1"],
        "alps_protocols": ["h2"],
        "alps_use_new_codepoint": true,
        "ocsp_stapling": true,
        "signed_cert_timestamps": true,
        "pre_shared_key": true,
        "psk_dhe_ke": true
      }
    }
  }
}
```

将上例保存为 `tls_profiles.json`。自定义目录会替代内置目录，未写的字段沿用 wreq 默认值。`transport.tls` 中显式填写的字段再覆盖预设。同步、异步 API 使用同一套字段。

```python
from pyv8c import Browser

with Browser(tls_profiles_path="tls_profiles.json", transport={"tls_profile": "local"}) as browser:
    caps = browser.transport_capabilities
    print(caps["cipher_suites"])          # 当前后端可配置的套件
    print(browser.transport["tls"]["cipher_suites"])  # 文件生效值
    with browser.new_profile(transport={
        "tls": {"alpn_protocols": ["http/1.1"], "alps_protocols": [], "trust_anchors": None}
    }) as profile:
        assert profile.transport["tls"]["alpn_protocols"] == ["http/1.1"]
        assert "alps_use_new_codepoint" not in profile.transport["tls"]
        assert "trust_anchors" not in profile.transport["tls"]
        assert browser.transport["tls"]["trust_anchors"] == ["0102", "abcd"]
```

## 选择套件和信任锚

`cipher_suites.tls12` 和 `tls13` 各自按列表顺序选择，列表整体替换，`[]` 恢复该版本的后端默认。请填写单个套件名，不接受 `ALL`、冒号表达式或通配规则。TLS 1.2 接受 IANA 和 BoringSSL 名称，生效快照统一使用 BoringSSL 名；同一套件用两种名称重复填写会报错。TLS 1.3 使用 wreq 类型化接口提供的标准名称。

`browser.transport_capabilities` 返回当前构建的能力信息：

| 字段 | 用途 |
| --- | --- |
| `cipher_suites` | 传给 wreq 的可配置范围。`tls12` 来自本机绑定的 BoringSSL 在 TLS 1.3 之前的套件清单；`tls13` 来自 wreq 的类型映射。不表示默认发送或能与特定服务器协商。 |
| `tls12_iana_names` | TLS 1.2 套件 IANA 名称到 BoringSSL 名称的映射。 |

TLS 1.2 配置只接受本机 BoringSSL 清单中的名称（IANA 或 BoringSSL 写法），不会因套件使用 CBC、静态 RSA、DHE 或 PSK 而被 pyv8c 拒绝。名称仍会规范化成 BoringSSL 写法，重复项和未知名称仍是配置错误。后端清单表示它能识别该名称，不保证当前客户端配置、服务器证书/参数或本地服务器都能完成协商。

未知套件报 `unsupported`，附带列表下标；配置整体失败，不会静默删掉某一项。同步和异步 API 都可用 `profile.transport.get("tls", {}).get("cipher_suites", {}).get("tls12")` 读取合并后的配置顺序；缺省时由后端决定。能力表的排列顺序不是发送顺序，实际发送与协商结果以 ClientHello 和握手为准。

`tls.trust_anchors` 按顺序声明服务器选择证书链时可参考的 ID。示例中的 ID 仅供本机测试。它们不授予信任，真正的证书验证仍由根库和主机名决定。`trust_anchors_scope` 是目录中单个预设的字段，与 `metadata`、`tls` 同级，只能和预设内的 ID 列表一起使用：

- `independent`（省略时默认）：修改 `ca_pem` 不改变列表。
- `profile_roots`：有效 `ca_pem` 文本与预设不同（包括切回内置根库）时，省略该预设的 ID。重新指定相同文本不会清除。

Browser 或 Profile 直接指定的 `tls.trust_anchors` 优先于上述规则。`[]` 表示发送空列表，`null` 表示省略扩展。限制到 TLS 1.2 时此扩展不可用。

## 内置预设

`tls_profile` 选择一组可覆盖的 TLS 默认值。省略时使用 wreq 的默认设置。预设不会随 IDL、User-Agent 或运行环境自动切换，也不代表完整的 Chrome 网络栈。

需要为本机安装的 Chrome 新版本生成 profile 时，使用 [generate_profile.py](../tools/tls/generate_profile.py)。该工具通过本地回环服务捕获实际 ClientHello 并映射成目录格式；它不下载浏览器，也不从旧 profile 推测新参数。默认输出到标准输出，可用 `--output build/tls-profiles/chrome159.json` 保存独立目录。先用 pyv8c 加载并校验生成结果，再使用 `compare_profiles.py` 与同一台 Chrome 对照；确认后才用 `--update-catalog src/pyv8c/tls_profiles.json` 写入内置目录。完整用法见 [tools/tls/README.md](../tools/tls/README.md#从本机-chrome-生成-profile)。

| 预设 | TLS 1.3 签名偏好 | 签名算法 GREASE | Brotli 证书压缩 |
| --- | --- | --- | --- |
| `chrome145` | 原有的 ECDSA、RSA 列表 | 关闭 | 开启 |
| `chrome154` | 优先 ML-DSA-44、65、87，保留上述列表 | 开启 | 开启 |

两种[内置预设](../src/pyv8c/tls_profiles.json)均声明 ALPN `h2, http/1.1`、ALPS `h2`（17613）、OCSP、SCT 和 ECH GREASE，启用会话缓存、一般 GREASE 和扩展随机排列。只指定 `alpn_protocols: ["http/1.1"]` 或 `[]` 时，Rust 会清除与之冲突的预设 ALPS；显式指定的 ALPS 仍需满足 ALPN 约束。

`chrome154` 的信任锚 ID 取 Chrome 154 声明与当前 `webpki-root-certs 1.0.12` 的交集。根据 Chromium 154 的 `net/data/ssl/chrome_root_store/root_store.textproto` 把 ID 映射到证书 SHA-256，然后与打包根证书的 DER 摘要核对。更新根库时需要重新核对。该预设在 JSON 中选择 `profile_roots`，更换 CA 时会省略预设 ID。

### 本机 Chrome 对照

使用 [compare_profiles.py](../tools/tls/compare_profiles.py) 串行启动 Windows Chrome for Testing 145.0.7632.162 和 154.0.8030.0。每版、每种 Python 模式分别对 `localhost` 和 `127.0.0.1` 各测 5 轮。两端使用同一临时证书、相同服务代码和独立监听端口。pyv8c 先采集默认信任库拒绝临时证书前发出的 ClientHello，再用临时 CA 完成握手和重连。服务端只接受 HTTP/1.1，每次响应后关闭 TCP；HTTP/2 互操作由独立回环用例验证。

| 默认首次握手 | Chrome 145 | Chrome 154 |
| --- | --- | --- |
| 缺少或多出的扩展编号（归一化 GREASE） | 无 | 无 |
| 非 GREASE 套件数（Chrome / pyv8c） | 15 / 15 | 15 / 15 |
| 信任锚 ID 数（Chrome / pyv8c） | 0 / 0 | 28 / 28 |
| 归一化 GREASE 和随机扩展排列后的字段差异 | 无 | 无 |

两份预设按 JSON 中的列表发送各自声明的套件。Chrome 145 和 154 的实测 TLS 1.2 列表均包含 12 项，其中有 CBC 和静态 RSA 套件；两份预设都按抓取顺序发送这些套件。145 不发送信任锚扩展，154 发送实测的 28 个 ID。使用同一临时 CA 和回环服务、对 GREASE 值和随机扩展排列作归一化后，两份预设在 `localhost` 与 `127.0.0.1` 的 ClientHello 字段对照均为零差异；每种地址下 5 轮新握手和恢复握手均成功。GREASE 数值及扩展排列每次连接都会变化，因而原始字节和未归一化列表顺序不保证相同。

在临时 CA 场景下，Chrome 154 仍发送自身的信任锚 ID，pyv8c 会按上面的规则省略该扩展。两个预设在 3.15 和 3.15t 上分别各有 10/10 次重连成功恢复 TLS 1.3 会话。运行命令见[回环验证说明](../tools/tls/README.md#运行)。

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

显式设置优先。普通列表用 `[]` 清除，标量用 `None` 恢复后端默认，`False` 表示明确关闭。`alpn_protocols` 和 `trust_anchors` 的空列表有协议含义，需用 `None` 恢复默认。切换预设不会移除从 Browser 继承的显式设置。完整规则见[继承和清除](NETWORK.md#继承和清除)。

## 独立设置 HTTPS 策略

无需选择预设。下面的示例仅指定 TLS 1.3 套件，不限制连接只能协商 TLS 1.3。若服务端只允许 TLS 1.2，仍可使用后端默认的 TLS 1.2 套件。若只允许 TLS 1.3，应另设 `min_version`。

```python
from pyv8c import Browser

with Browser(transport={"tls": {"cipher_suites": {"tls13": ["TLS_AES_128_GCM_SHA256"]}}}) as browser:
    print(browser.transport)
    print(browser.transport_capabilities["cipher_suites"])
```

所有高级字段均放在 `transport["tls"]` 下。算法名、组名和支持的扩展名以当前 wheel 的 `browser.transport_capabilities` 为准。新增字段直接映射当前锁定的 wreq；它们不会启用 wreq-util 的 HTTP/2 参数或默认请求头。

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
| `alpn_protocols` | 可选 `["h2", "http/1.1"]`，控制 ALPN 顺序；传空数组表示不发送 ALPN。 |
| `alps_protocols` | 允许 `h2`、`http/1.1`，必须允许 TLS 1.3 且包含在 ALPN 声明中。`[]` 关闭 ALPS，同时清除来自预设的编码选择。 |
| `alps_use_new_codepoint` | `True` 选用 17613，需要非空 ALPS 列表；`False` 选用 17513。 |
| `session_ticket` | 控制会话票据扩展（35），与客户端缓存开关分开。 |
| `ech_grease` | 可选 `default`、`aes_128_gcm`、`chacha20_poly1305`、`nss_pre_3_127`、`nss_3_127`。仅生成 ECH GREASE 扩展，不提供真实 ECH 加密。`None` 恢复默认关闭。 |
| `ocsp_stapling`、`signed_cert_timestamps` | 请求 OCSP stapling 或 SCT；服务端没有对应数据时不会凭空生成。 |
| `record_size_limit` | RFC 8449 记录大小限制，范围 `64..16385` 字节（含两端）。TLS 1.2 的有效上限是 16384。 |
| `pre_shared_key` | 开启当前 Profile 的 wreq 客户端会话缓存，允许新连接恢复会话。无外部 PSK 密钥输入。 |
| `psk_dhe_ke` | 控制 TLS 1.3 的 PSK + (EC)DHE 模式声明。默认开启；关闭可能导致无法恢复 TLS 1.3 会话。 |
| `psk_skip_session_ticket` | `True` 需要 `pre_shared_key=True`。在使用缓存会话时跳过扩展 35，不影响首次握手。 |
| `renegotiation` | 控制安全重协商扩展的声明，不能让 TLS 1.3 支持重协商。 |
| `delegated_credentials` | TLS 1.3 委托凭据签名算法列表，取值见 `transport_capabilities["delegated_credentials"]`。`[]` 不发送该扩展。 |
| `trust_anchors` | 每项是 1–255 字节的十六进制 Trust Anchor ID，不带 `0x`，不得重复。`[]` 发送空列表，`None` 省略扩展。不会添加信任根或替代 `ca_pem`。 |
| `server_padding` | 请求 TLS 1.3 EncryptedExtensions padding，范围 `0..=16384`，对端可以忽略。 |

Profile 将 `max_version` 限制为 `"1.2"` 时，Rust 自动移除仅由预设提供的 TLS 1.3 套件、ML-DSA、密钥共享、证书压缩、ALPS、ECH GREASE、委托凭据、信任锚 ID 和服务端填充。若冲突项来自 Browser 的显式设置，需同时清除，例如 `{"tls": {"max_version": "1.2", "key_shares": [], "ech_grease": None}}`。协议下限和签名列表也必须允许 TLS 1.2。

`wreq-python` 的配置名与锁定版 Rust API 并非一一对应。当前不提供 AES 硬件覆盖、`preserve_tls13_cipher_list`、HTTP/3、任意扩展字节或 HTTP/2 SETTINGS 配置。TLS 1.3 套件使用 `cipher_suites.tls13`；证书压缩只接入了 Brotli。

当前 wreq 用同一份 `sigalgs` 配置签名及验签偏好，不能为两者单独设置不同列表。这里验证的是服务端证书链与握手签名，不包括客户端证书认证。压缩证书的解压输出最多 100 KiB，且必须与声明长度一致。普通和压缩证书使用同一套证书链与主机名校验。

## 本地 HTTPS 互操作验证

在仓库根目录运行[回环验证脚本](../tools/tls/verify_transport.py)和[套件范围验证脚本](../tools/tls/verify_cipher_suites.py)。驱动 Python 需安装 `cryptography`，`node` 需在 PATH 中；`--python` 指向已经安装待测 wheel 的解释器。以下示例使用两个独立环境，按本机路径替换。

```powershell
python tools/tls/verify_transport.py --python build/runtime-ninja/verify-315/Scripts/python.exe --output build/transport-315.json
python tools/tls/verify_transport.py --python build/runtime-ninja/verify-315t/Scripts/python.exe --output build/transport-315t.json
python tools/tls/verify_cipher_suites.py --python build/runtime-ninja/verify-315/Scripts/python.exe --output build/cipher-suites-315.json
python tools/tls/verify_cipher_suites.py --python build/runtime-ninja/verify-315t/Scripts/python.exe --output build/cipher-suites-315t.json
```

脚本使用临时证书和本机回环服务，检查 TLS 1.2/1.3、单独指定 TLS 1.3 套件、HTTP/2、gzip、代理隧道、连接复用与隔离，以及协议不兼容、证书不受信、主机名不符时的失败。它还检查响应停顿与持续读取的区别、操作超时和取消关闭后的连接释放。套件范围脚本逐项写入后端识别的 TLS 1.2/1.3 列表，通过抓取 ClientHello 确认是否实际发送，并尝试使用匹配的本地服务端套件完成握手。报告将 ClientHello 可见性、握手成功和服务端/套件不兼容分开记录；当前 wreq 没有 PSK 密钥回调，因此 PSK 套件会被后端在 ClientHello 之前停用并单独计数。

当前 Windows 构建的清单为 29 个 TLS 1.2 套件和 3 个 TLS 1.3 套件。逐项回环结果（CPython 3.15 与 3.15t 相同）是 27 个套件完成真实握手，5 个 PSK 套件在没有 PSK 客户端回调时由 BoringSSL 在 ClientHello 前停用；没有套件被 pyv8c 的配置校验拒绝。

结果中 `protocols` 与 `tls13_independent` 是服务端实际协商结果。`client_hello.extended` 记录自定义预设及覆盖值。服务端每次响应后关闭 TCP，`first`、`resumed`、`isolated` 通过服务端的 `session_reused` 区分首次握手、同一 Profile 恢复、新 Profile 独立握手。`protocols` 子项检查强制 ALPN 后实际使用的 HTTP 版本。ALPS、ECH GREASE、OCSP/SCT 请求、委托凭据、信任锚、记录大小与填充验证的是 ClientHello 声明，不表示服务端协商或履行了这些请求。

另有两项专项验证，以下命令使用同一个已安装 wheel 的环境；切换 `verify-315t` 可复测自由线程模式。

```powershell
python tools/tls/verify_mldsa.py --python build/runtime-ninja/verify-315/Scripts/python.exe --output build/mldsa-315.json
python tools/tls/verify_certificate.py --python build/runtime-ninja/verify-315/Scripts/python.exe --output build/certificate-315.json
```

- [签名与证书链](../tools/tls/verify_mldsa.py)：需要 OpenSSL 3.5+ 命令行（可用 `--openssl` 指定）和带相应 SSL 支持的 Python 3.15。临时 CA 签发独立叶证书，服务端记录 `CertificateVerify` 所选算法，另测不受信、主机名不匹配和无共同签名算法。
- [证书压缩](../tools/tls/verify_certificate.py)：需要 MSVC、PowerShell、Node.js 和驱动环境的 `cryptography`。使用本地构建的 BoringSSL 缓存，可用 `--boringssl` 指定含 `include/` 和 `lib/` 的目录。临时服务端验证普通证书、压缩证书和错误消息，不进入生产 SDK。
