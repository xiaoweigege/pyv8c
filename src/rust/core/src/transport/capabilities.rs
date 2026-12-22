//! Public names mapped to options of the pinned wreq backend.
use wreq::tls::{ExtensionType, KeyShare, Tls13Cipher};

pub(super) const PROXY_SCHEMES: [&str; 2] = ["http", "https"];
pub(super) const ECDHE_AEAD: [&str; 6] = [
    "ECDHE-ECDSA-AES128-GCM-SHA256",
    "ECDHE-RSA-AES128-GCM-SHA256",
    "ECDHE-ECDSA-AES256-GCM-SHA384",
    "ECDHE-RSA-AES256-GCM-SHA384",
    "ECDHE-ECDSA-CHACHA20-POLY1305",
    "ECDHE-RSA-CHACHA20-POLY1305",
];
pub(super) const TLS13_CIPHERS: &[(&str, Tls13Cipher)] = &[
    ("TLS_AES_128_GCM_SHA256", Tls13Cipher::AES_128_GCM_SHA256),
    ("TLS_AES_256_GCM_SHA384", Tls13Cipher::AES_256_GCM_SHA384),
    (
        "TLS_CHACHA20_POLY1305_SHA256",
        Tls13Cipher::CHACHA20_POLY1305_SHA256,
    ),
];
pub(super) const GROUPS: &[(&str, KeyShare)] = &[
    ("X25519", KeyShare::X25519),
    ("P-256", KeyShare::P256),
    ("P-384", KeyShare::P384),
    ("P-521", KeyShare::P521),
    ("X25519MLKEM768", KeyShare::X25519_MLKEM768),
    ("MLKEM1024", KeyShare::MLKEM1024),
];
pub(super) const EXTENSIONS: &[(&str, ExtensionType)] = &[
    ("server_name", ExtensionType::SERVER_NAME),
    ("status_request", ExtensionType::STATUS_REQUEST),
    ("supported_groups", ExtensionType::SUPPORTED_GROUPS),
    ("signature_algorithms", ExtensionType::SIGNATURE_ALGORITHMS),
    (
        "application_layer_protocol_negotiation",
        ExtensionType::APPLICATION_LAYER_PROTOCOL_NEGOTIATION,
    ),
    ("ec_point_formats", ExtensionType::EC_POINT_FORMATS),
    (
        "extended_master_secret",
        ExtensionType::EXTENDED_MASTER_SECRET,
    ),
    ("session_ticket", ExtensionType::SESSION_TICKET),
    ("supported_versions", ExtensionType::SUPPORTED_VERSIONS),
    ("cookie", ExtensionType::COOKIE),
    (
        "psk_key_exchange_modes",
        ExtensionType::PSK_KEY_EXCHANGE_MODES,
    ),
    ("pre_shared_key", ExtensionType::PRE_SHARED_KEY),
    ("early_data", ExtensionType::EARLY_DATA),
    (
        "certificate_authorities",
        ExtensionType::CERTIFICATE_AUTHORITIES,
    ),
    (
        "signature_algorithms_cert",
        ExtensionType::SIGNATURE_ALGORITHMS_CERT,
    ),
    ("key_share", ExtensionType::KEY_SHARE),
    ("renegotiate", ExtensionType::RENEGOTIATE),
    ("delegated_credential", ExtensionType::DELEGATED_CREDENTIAL),
    ("application_settings", ExtensionType::APPLICATION_SETTINGS),
    (
        "application_settings_old",
        ExtensionType::APPLICATION_SETTINGS_OLD,
    ),
    (
        "encrypted_client_hello",
        ExtensionType::ENCRYPTED_CLIENT_HELLO,
    ),
    (
        "certificate_timestamp",
        ExtensionType::CERTIFICATE_TIMESTAMP,
    ),
    ("next_proto_neg", ExtensionType::NEXT_PROTO_NEG),
    ("record_size_limit", ExtensionType::RECORD_SIZE_LIMIT),
    ("padding", ExtensionType::PADDING),
    ("srtp", ExtensionType::SRTP),
    (
        "quic_transport_parameters_legacy",
        ExtensionType::QUIC_TRANSPORT_PARAMETERS_LEGACY,
    ),
    (
        "quic_transport_parameters_standard",
        ExtensionType::QUIC_TRANSPORT_PARAMETERS_STANDARD,
    ),
    ("certificate_compression", ExtensionType::CERT_COMPRESSION),
];
pub(super) fn names<'a, T>(entries: &'a [(&'a str, T)]) -> impl Iterator<Item = &'a str> + Clone {
    entries.iter().map(|entry| entry.0)
}
