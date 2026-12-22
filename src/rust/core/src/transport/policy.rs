//! Public policy: only supported AEAD/ECDHE suites, independent of the selected preset.
use super::{
    Settings, TlsVersion,
    capabilities::{ECDHE_AEAD, EXTENSIONS, GROUPS, TLS13_CIPHERS, names},
};
use anyhow::{Result, ensure};
use std::collections::HashSet;

pub(super) const TLS12_CIPHERS: [&str; 6] = ECDHE_AEAD;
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
    TLS12_SIGNATURES
        .into_iter()
        .chain(SHARED_SIGNATURES)
        .chain(ML_DSA)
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

pub(super) fn validate(settings: &Settings) -> Result<()> {
    let tls = &settings.tls;
    if let (Some(min), Some(max)) = (tls.min_version, tls.max_version) {
        ensure!(
            min <= max,
            "transport.tls.min_version exceeds transport.tls.max_version"
        );
    }
    let ciphers = &tls.cipher_suites;
    distinct_supported(
        "cipher_suites.tls12",
        &ciphers.tls12,
        TLS12_CIPHERS.into_iter(),
    )?;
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
    ensure!(
        tls.certificate_compression.is_empty() || tls.max_version != Some(TlsVersion::V12),
        "transport.tls.certificate_compression requires TLS 1.3"
    );
    distinct_supported("key_shares", &tls.key_shares, names(GROUPS))?;
    if !tls.key_shares.is_empty() {
        ensure!(
            tls.max_version != Some(TlsVersion::V12),
            "transport.tls.key_shares require TLS 1.3"
        );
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
