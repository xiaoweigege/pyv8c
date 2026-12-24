"""HTTP request/response snapshots and Profile transport settings."""

from collections.abc import Callable
from os import PathLike
from typing import Literal, NamedTuple, TypedDict

_EchGrease = Literal["default", "aes_128_gcm", "chacha20_poly1305", "nss_pre_3_127", "nss_3_127"]


class CipherSuites(TypedDict, total=False):
    """Ordered cipher names. TLS 1.2 accepts BoringSSL and IANA names."""

    tls12: list[str]
    tls13: list[str]


class TLSOptions(TypedDict, total=False):
    min_version: Literal["1.2", "1.3"] | None
    max_version: Literal["1.2", "1.3"] | None
    ca_pem: str | None
    cipher_suites: CipherSuites
    curves: list[str]
    sigalgs: list[str]
    key_shares: list[str]
    extension_order: list[str]
    permute_extensions: bool | None
    certificate_compression: list[Literal["brotli"]]
    grease_sigalgs: bool | None
    grease: bool | None
    alpn_protocols: list[Literal["h2", "http/1.1"]] | None
    alps_protocols: list[Literal["h2", "http/1.1"]]
    alps_use_new_codepoint: bool | None
    session_ticket: bool | None
    ech_grease: _EchGrease | None
    ocsp_stapling: bool | None
    signed_cert_timestamps: bool | None
    record_size_limit: int | None
    pre_shared_key: bool | None
    psk_dhe_ke: bool | None
    psk_skip_session_ticket: bool | None
    renegotiation: bool | None
    delegated_credentials: list[str]
    trust_anchors: list[str] | None
    server_padding: int | None


class Transport(TypedDict, total=False):
    """Common transport settings plus optional advanced TLS controls."""

    tls_profile: str | None
    tls: TLSOptions
    connect_timeout_ms: int | None
    read_timeout_ms: int | None
    proxy: str | None


type TransportInput = str | PathLike[str] | Transport | None


class TransportCapabilities(TypedDict):
    proxy_schemes: list[str]
    timeout_fields: list[str]
    tls_versions: list[str]
    tls_profiles: list[str]
    tls_fields: list[str]
    backend_cipher_suites: CipherSuites
    tls12_restrictions: dict[
        str, list[Literal["requires_aead", "requires_ecdhe", "requires_rsa_or_ecdsa_auth"]]
    ]
    tls12_iana_names: dict[str, str]
    cipher_suites: CipherSuites
    curves: list[str]
    key_shares: list[str]
    sigalgs: list[str]
    extension_order: list[str]
    certificate_compression: list[Literal["brotli"]]
    alpn_protocols: list[Literal["h2", "http/1.1"]]
    alps_protocols: list[Literal["h2", "http/1.1"]]
    ech_grease: list[_EchGrease]
    delegated_credentials: list[str]
    defaults: Transport
    notes: dict[str, str]


class Request(NamedTuple):
    url: str
    method: str
    headers: tuple[tuple[str, str], ...]
    body: bytes


class Response(NamedTuple):
    status: int
    body: bytes = b""
    headers: tuple[tuple[str, bytes], ...] = ()
    url: str = ""


class RequestOptions(TypedDict, total=False):
    method: str
    headers: list[tuple[str, str]] | None
    body: bytes | None
    credentials: str
    cors_origin: str | None
    timeout: float


type Hook = Callable[[Request], Response | None]


def _bind(callback: Hook | None):
    if callback is None:
        return None
    if not callable(callback):
        raise TypeError("Expected a callable HTTP hook")

    def run(url, method, headers, body):
        value = callback(Request(url, method, tuple(headers), bytes(body)))
        if value is not None and not isinstance(value, Response):
            raise TypeError("Expected Response or None from HTTP hook")
        return value

    return run
