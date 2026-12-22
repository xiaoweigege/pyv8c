//! Only this module builds clients. Session owns redirects, cancellation and pools.
use super::{
    TlsVersion, TransportConfig,
    capabilities::{EXTENSIONS, GROUPS, PROXY_SCHEMES, TLS13_CIPHERS},
};
use anyhow::{Context, Result, ensure};
use std::{num::NonZeroU32, time::Duration};
use wreq::tls::{TlsOptions, trust::CertStore};

impl From<TlsVersion> for wreq::tls::TlsVersion {
    fn from(version: TlsVersion) -> Self {
        match version {
            TlsVersion::V12 => Self::TLS_1_2,
            TlsVersion::V13 => Self::TLS_1_3,
        }
    }
}

// The backend's PEM stack reader tolerates unrelated text and empty stacks.
// A configured trust bundle must consist entirely of complete certificates.
pub(super) fn trust_roots(pem: &str) -> Result<CertStore> {
    const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
    const END: &str = "-----END CERTIFICATE-----";
    let pem = pem.trim();
    ensure!(!pem.is_empty(), "empty transport.tls.ca_pem");
    let mut store = CertStore::builder();
    for block in pem.split_inclusive(END) {
        let block = block.trim_start();
        let content = block.strip_prefix(BEGIN).and_then(|s| s.strip_suffix(END));
        ensure!(
            content.is_some_and(|s| !s.contains("-----")),
            "invalid transport.tls.ca_pem"
        );
        store = store.add_pem_cert(block.as_bytes());
    }
    store.build().context("invalid transport.tls.ca_pem")
}

pub(super) fn proxy(address: &str) -> Result<wreq::Proxy> {
    // Do not let a lossy URL conversion turn an unsupported route into a direct connection.
    const ERROR: &str = "transport.proxy must be an HTTP(S) origin without credentials";
    let url = url::Url::parse(address).context(ERROR)?;
    let authority = address.split_once("://").context(ERROR)?.1;
    let authority = authority.strip_suffix('/').unwrap_or(authority);
    ensure!(
        PROXY_SCHEMES.contains(&url.scheme())
            && url.has_host()
            && url.port().is_some_and(|port| port != 0)
            && url.username().is_empty()
            && url.password().is_none()
            && !authority.is_empty()
            && !authority.ends_with(':')
            && !authority.contains(['@', '/', '\\', '?', '#'])
            && !address.contains(char::is_whitespace)
            && !address.contains(char::is_control),
        ERROR
    );
    wreq::Proxy::all(url.as_str()).context(ERROR)
}

fn convert<T: Copy>(values: &[String], entries: &[(&str, T)]) -> Result<Vec<T>> {
    values
        .iter()
        .map(|value| {
            entries
                .iter()
                .find(|(name, _)| *name == value)
                .map(|entry| entry.1)
                .with_context(|| format!("missing validated TLS mapping: {value}"))
        })
        .collect()
}

impl TransportConfig {
    pub(crate) fn client(&self) -> Result<wreq::Client> {
        let settings = &self.0.effective;
        let tls = &settings.tls;
        let mut options = TlsOptions::builder()
            .min_tls_version(tls.min_version.map(wreq::tls::TlsVersion::from))
            .max_tls_version(tls.max_version.map(wreq::tls::TlsVersion::from))
            .permute_extensions(tls.permute_extensions)
            .grease_sigalgs_enabled(tls.grease_sigalgs)
            .grease_enabled(tls.grease);
        let ciphers = &tls.cipher_suites;
        if !ciphers.tls12.is_empty() {
            options = options.cipher_list(ciphers.tls12.join(":"));
        }
        if !ciphers.tls13.is_empty() {
            options = options.tls13_cipher_list(convert(&ciphers.tls13, TLS13_CIPHERS)?);
        }
        if !tls.curves.is_empty() {
            options = options.curves_list(tls.curves.join(":"));
        }
        if !tls.sigalgs.is_empty() {
            options = options.sigalgs_list(tls.sigalgs.join(":"));
        }
        if !tls.key_shares.is_empty() {
            options = options.key_shares(convert(&tls.key_shares, GROUPS)?);
        }
        if !tls.extension_order.is_empty() {
            options = options.extension_permutation(convert(&tls.extension_order, EXTENSIONS)?);
        }
        if !tls.certificate_compression.is_empty() {
            options = options.certificate_compressors(super::certificate::BROTLI);
        }
        let mut client = wreq::Client::builder()
            .redirect(wreq::redirect::Policy::none())
            .no_proxy()
            .tls_options(options.build());
        if let Some(roots) = &tls.roots {
            client = client.tls_cert_store(roots.clone());
        }
        if let Some(proxy) = &settings.route {
            client = client.proxy(proxy.clone());
        }
        let duration = |ms: NonZeroU32| Duration::from_millis(ms.get().into());
        if let Some(ms) = settings.connect_timeout_ms {
            client = client.connect_timeout(duration(ms));
        }
        if let Some(ms) = settings.read_timeout_ms {
            client = client.read_timeout(duration(ms));
        }
        Ok(client.build()?)
    }
}
