//! Public policy: only supported AEAD/ECDHE suites, independent of the selected preset.
use super::{
    Settings, TlsVersion,
    capabilities::{
        ALPN_PROTOCOLS, ALPS_PROTOCOLS, ECH_POLICIES, EXTENSIONS, GROUPS, TLS13_CIPHERS,
        Tls12Cipher, names, tls12_ciphers,
    },
};
use anyhow::{Context, Result, ensure};
use btls::nid::Nid;
use std::collections::HashSet;

pub(super) fn restrictions(cipher: &Tls12Cipher) -> Vec<&'static str> {
    let mut reasons = Vec::new();
    if !cipher.aead {
        reasons.push("requires_aead");
    }
    if cipher.kx != Some(Nid::KX_ECDHE) {
        reasons.push("requires_ecdhe");
    }
    if !matches!(cipher.auth, Some(Nid::AUTH_RSA | Nid::AUTH_ECDSA)) {
        reasons.push("requires_rsa_or_ecdsa_auth");
    }
    reasons
}

fn normalize_tls12(values: &mut [String]) -> Result<()> {
    let mut seen = HashSet::new();
    for (index, value) in values.iter_mut().enumerate() {
        let field = format!("transport.tls.cipher_suites.tls12[{index}]");
        let suite = tls12_ciphers()?
            .iter()
            .find(|c| value == c.name || c.iana == Some(value.as_str()))
            .with_context(|| format!("unsupported {field} entry: {value}"))?;
        let reasons = restrictions(suite);
        ensure!(
            reasons.is_empty(),
            "{field} blocked by TLS policy: {value} ({})",
            reasons.join(", ")
        );
        ensure!(seen.insert(suite.name), "duplicate {field} entry: {value}");
        if value != suite.name {
            *value = suite.name.to_owned();
        }
    }
    Ok(())
}

const TLS12_SIGNATURES: [&str; 3] = ["rsa_pkcs1_sha256", "rsa_pkcs1_sha384", "rsa_pkcs1_sha512"];
const SHARED_SIGNATURES: [&str; 7] = [
    "ecdsa_secp256r1_sha256",
    "ecdsa_secp384r1_sha384",
    "ecdsa_secp521r1_sha512",
    "rsa_pss_rsae_sha256",
    "rsa_pss_rsae_sha384",
    "rsa_pss_rsae_sha512",
    "ed25519",
];
pub(super) const ML_DSA: [&str; 3] = ["mldsa44", "mldsa65", "mldsa87"];
pub(super) const CERTIFICATE_COMPRESSION: [&str; 1] = ["brotli"];

pub(super) fn signatures() -> impl Iterator<Item = &'static str> + Clone {
    TLS12_SIGNATURES.into_iter().chain(tls13_signatures())
}

pub(super) fn tls13_signatures() -> impl Iterator<Item = &'static str> + Clone {
    SHARED_SIGNATURES.into_iter().chain(ML_DSA)
}

fn distinct_supported<'a>(
    field: &str,
    values: &[String],
    supported: impl Iterator<Item = &'a str> + Clone,
) -> Result<()> {
    let mut seen = HashSet::new();
    for value in values {
        ensure!(
            supported.clone().any(|name| name == value),
            "unsupported transport.tls.{field} entry: {value}"
        );
        ensure!(
            seen.insert(value),
            "duplicate transport.tls.{field} entry: {value}"
        );
    }
    Ok(())
}

pub(super) fn validate_and_normalize(settings: &mut Settings) -> Result<()> {
    let tls = &mut settings.tls;
    if let (Some(min), Some(max)) = (tls.min_version, tls.max_version) {
        ensure!(
            min <= max,
            "transport.tls.min_version exceeds transport.tls.max_version"
        );
    }
    let ciphers = &mut tls.cipher_suites;
    normalize_tls12(&mut ciphers.tls12)?;
    distinct_supported("cipher_suites.tls13", &ciphers.tls13, names(TLS13_CIPHERS))?;
    ensure!(
        ciphers.tls13.is_empty() || tls.max_version != Some(TlsVersion::V12),
        "transport.tls.cipher_suites.tls13 conflicts with transport.tls.max_version 1.2"
    );
    distinct_supported("curves", &tls.curves, names(GROUPS))?;
    distinct_supported("sigalgs", &tls.sigalgs, signatures())?;
    ensure!(
        tls.sigalgs.is_empty()
            || tls.min_version != Some(TlsVersion::V13)
            || tls
                .sigalgs
                .iter()
                .any(|name| !TLS12_SIGNATURES.contains(&name.as_str())),
        "transport.tls.sigalgs has no TLS 1.3-compatible algorithm"
    );
    ensure!(
        tls.sigalgs.is_empty()
            || tls.max_version != Some(TlsVersion::V12)
            || tls
                .sigalgs
                .iter()
                .any(|name| !ML_DSA.contains(&name.as_str())),
        "transport.tls.sigalgs has no TLS 1.2-compatible algorithm"
    );
    distinct_supported("extension_order", &tls.extension_order, names(EXTENSIONS))?;
    ensure!(
        tls.extension_order.is_empty() || tls.permute_extensions != Some(true),
        "transport.tls.permute_extensions conflicts with transport.tls.extension_order"
    );
    distinct_supported(
        "certificate_compression",
        &tls.certificate_compression,
        CERTIFICATE_COMPRESSION.into_iter(),
    )?;
    let alpn = tls.alpn_protocols.as_deref().unwrap_or_default();
    let alps = &tls.alps_protocols;
    distinct_supported("alpn_protocols", alpn, names(ALPN_PROTOCOLS))?;
    distinct_supported("alps_protocols", alps, names(ALPS_PROTOCOLS))?;
    ensure!(
        tls.alpn_protocols.is_none() || alps.iter().all(|protocol| alpn.contains(protocol)),
        "transport.tls.alps_protocols must be included in transport.tls.alpn_protocols"
    );
    ensure!(
        tls.alps_use_new_codepoint != Some(true) || !alps.is_empty(),
        "transport.tls.alps_use_new_codepoint requires transport.tls.alps_protocols"
    );
    ensure!(
        tls.psk_skip_session_ticket != Some(true) || tls.pre_shared_key == Some(true),
        "transport.tls.psk_skip_session_ticket requires transport.tls.pre_shared_key"
    );
    if let Some(policy) = &tls.ech_grease {
        ensure!(
            names(ECH_POLICIES).any(|name| name == policy),
            "unsupported transport.tls.ech_grease: {policy}"
        );
    }
    distinct_supported(
        "delegated_credentials",
        &tls.delegated_credentials,
        tls13_signatures(),
    )?;
    if tls.max_version == Some(TlsVersion::V12) {
        for (field, configured) in [
            ("alps_protocols", !alps.is_empty()),
            ("ech_grease", tls.ech_grease.is_some()),
            (
                "delegated_credentials",
                !tls.delegated_credentials.is_empty(),
            ),
            ("trust_anchors", tls.trust_anchors.is_some()),
            ("server_padding", tls.server_padding.is_some()),
            (
                "certificate_compression",
                !tls.certificate_compression.is_empty(),
            ),
            ("key_shares", !tls.key_shares.is_empty()),
        ] {
            ensure!(!configured, "transport.tls.{field} requires TLS 1.3");
        }
    }
    if let Some(limit) = tls.record_size_limit {
        ensure!(
            (64..=16_385).contains(&limit),
            "transport.tls.record_size_limit must be in 64..=16385"
        );
    }
    if let Some(padding) = tls.server_padding {
        ensure!(
            padding <= 16_384,
            "transport.tls.server_padding must be at most 16384"
        );
    }
    if let Some(anchors) = &tls.trust_anchors {
        let mut encoded_len = 2;
        let mut seen = HashSet::new();
        for anchor in anchors {
            ensure!(
                !anchor.is_empty()
                    && anchor.len().is_multiple_of(2)
                    && anchor.len() <= 510
                    && anchor.bytes().all(|byte| byte.is_ascii_hexdigit()),
                "transport.tls.trust_anchors entries must be 1..=255-byte hexadecimal IDs"
            );
            ensure!(
                seen.insert(anchor.to_ascii_lowercase()),
                "duplicate transport.tls.trust_anchors entry"
            );
            encoded_len += 1 + anchor.len() / 2;
            ensure!(
                encoded_len <= u16::MAX as usize,
                "transport.tls.trust_anchors exceeds extension length"
            );
        }
    }
    distinct_supported("key_shares", &tls.key_shares, names(GROUPS))?;
    if !tls.key_shares.is_empty() {
        ensure!(
            !tls.curves.is_empty(),
            "transport.tls.curves is required when transport.tls.key_shares is set"
        );
        let mut curves = tls.curves.iter();
        for share in &tls.key_shares {
            ensure!(
                curves.any(|curve| curve == share),
                "transport.tls.key_shares must be an ordered subsequence of transport.tls.curves"
            );
        }
    }
    Ok(())
}
