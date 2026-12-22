//! Version defaults only. Explicit values, including resets, take precedence.
use super::{Settings, TlsVersion, capabilities, policy};
use anyhow::{Context, Result};
use serde_json::Value;

pub(super) struct Preset {
    preferred_tls13_signatures: &'static [&'static str],
    grease_sigalgs: bool,
}

pub(super) const PROFILES: &[(&str, Preset)] = &[
    (
        "chrome145",
        Preset {
            preferred_tls13_signatures: &[],
            grease_sigalgs: false,
        },
    ),
    (
        "chrome154",
        Preset {
            preferred_tls13_signatures: &policy::ML_DSA,
            grease_sigalgs: true,
        },
    ),
];

// Select the ECDHE/AEAD group, not every suite allowed by policy.
const CHROME_TLS12: [&str; 6] = capabilities::ECDHE_AEAD;
const CHROME_TLS13: [&str; 3] = [
    "TLS_AES_128_GCM_SHA256",
    "TLS_AES_256_GCM_SHA384",
    "TLS_CHACHA20_POLY1305_SHA256",
];
const CHROME_CURVES: [&str; 4] = ["X25519MLKEM768", "X25519", "P-256", "P-384"];
const CHROME_SIGALGS: [&str; 8] = [
    "ecdsa_secp256r1_sha256",
    "rsa_pss_rsae_sha256",
    "rsa_pkcs1_sha256",
    "ecdsa_secp384r1_sha384",
    "rsa_pss_rsae_sha384",
    "rsa_pkcs1_sha384",
    "rsa_pss_rsae_sha512",
    "rsa_pkcs1_sha512",
];

// Only supply missing leaves. An explicit [] or null selects the backend default.
pub(super) fn apply(settings: &mut Settings, explicit: &Value) -> Result<()> {
    let Some(profile) = settings.tls_profile.as_deref() else {
        return Ok(());
    };
    let (_, preset) = PROFILES
        .iter()
        .find(|(name, _)| *name == profile)
        .with_context(|| format!("unsupported transport.tls_profile: {profile}"))?;
    let input = &explicit["tls"];
    let ciphers = &input["cipher_suites"];
    let tls = &mut settings.tls;
    let supports_tls13 = tls.max_version != Some(TlsVersion::V12);
    if ciphers.get("tls12").is_none() && tls.min_version != Some(TlsVersion::V13) {
        tls.cipher_suites.tls12 = CHROME_TLS12.map(str::to_owned).into();
    }
    if ciphers.get("tls13").is_none() && supports_tls13 {
        tls.cipher_suites.tls13 = CHROME_TLS13.map(str::to_owned).into();
    }
    if input.get("curves").is_none() {
        tls.curves = CHROME_CURVES.map(str::to_owned).into();
    }
    if input.get("sigalgs").is_none() {
        let preferred = if supports_tls13 {
            preset.preferred_tls13_signatures
        } else {
            &[]
        };
        tls.sigalgs = preferred
            .iter()
            .chain(&CHROME_SIGALGS)
            .copied()
            .map(str::to_owned)
            .collect();
    }
    if supports_tls13 && input.get("certificate_compression").is_none() {
        tls.certificate_compression.push("brotli".to_owned());
    }
    if input.get("permute_extensions").is_none() && input.get("extension_order").is_none() {
        tls.permute_extensions = Some(true);
    }
    if input.get("grease").is_none() {
        tls.grease = Some(true);
    }
    if input.get("grease_sigalgs").is_none() && tls.grease == Some(true) {
        tls.grease_sigalgs = Some(preset.grease_sigalgs);
    }
    Ok(())
}
