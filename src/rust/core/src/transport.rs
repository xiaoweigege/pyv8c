//! Snapshot policy at Browser/Profile construction. Clients and pools belong to Session.
mod capabilities;
mod certificate;
mod client;
mod policy;
mod presets;

use anyhow::Result;
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{Error, MapAccess, Visitor},
};
use serde_json::Value;
use std::{collections::HashSet, fmt, num::NonZeroU32, sync::Arc};
use wreq::tls::trust::CertStore;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
enum TlsVersion {
    #[serde(rename = "1.2")]
    V12,
    #[serde(rename = "1.3")]
    V13,
}

fn compact(value: &mut Value) {
    match value {
        Value::Object(object) => {
            for child in object.values_mut() {
                compact(child);
            }
            object.retain(|_, child| {
                !child.is_null()
                    && !(child.is_object()
                        && child.as_object().is_some_and(serde_json::Map::is_empty))
                    && !(child.is_array() && child.as_array().is_some_and(Vec::is_empty))
            });
        }
        Value::Array(values) => values.iter_mut().for_each(compact),
        _ => {}
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct CipherSuites {
    tls12: Vec<String>,
    tls13: Vec<String>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Tls {
    min_version: Option<TlsVersion>,
    max_version: Option<TlsVersion>,
    ca_pem: Option<String>,
    cipher_suites: CipherSuites,
    curves: Vec<String>,
    sigalgs: Vec<String>,
    key_shares: Vec<String>,
    extension_order: Vec<String>,
    permute_extensions: Option<bool>,
    certificate_compression: Vec<String>,
    grease_sigalgs: Option<bool>,
    grease: Option<bool>,
    #[serde(skip)]
    roots: Option<CertStore>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Settings {
    tls_profile: Option<String>,
    tls: Tls,
    connect_timeout_ms: Option<NonZeroU32>,
    read_timeout_ms: Option<NonZeroU32>,
    proxy: Option<String>,
    #[serde(skip)]
    route: Option<wreq::Proxy>,
}

/// Parse a sparse patch. JSON objects merge by leaf; null, [] and false are
/// significant. Validate types here so diagnostics include the complete path.
struct Overlay<'a> {
    target: &'a mut Value,
    path: &'a str,
}

impl<'de> Visitor<'de> for Overlay<'_> {
    type Value = ();

    fn expecting(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "object at {}", self.path)
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<(), M::Error> {
        let mut seen = HashSet::new();
        while let Some(key) = map.next_key::<String>()? {
            let path = format!("{}.{key}", self.path);
            if !seen.insert(key.clone()) {
                return Err(M::Error::custom(format!("duplicate field {path}")));
            }
            if key.contains('.') {
                return Err(M::Error::custom(format!("unknown field {path}")));
            }
            if matches!(
                path.as_str(),
                "transport.tls" | "transport.tls.cipher_suites"
            ) {
                let mut child = self
                    .target
                    .get_mut(&key)
                    .map(Value::take)
                    .unwrap_or_default();
                map.next_value_seed(Overlay {
                    target: &mut child,
                    path: &path,
                })?;
                if !child.is_null() {
                    self.target[key] = child;
                }
                continue;
            }
            let value: Value = map.next_value()?;
            let valid = match path.as_str() {
                "transport.tls_profile" | "transport.proxy" | "transport.tls.ca_pem" => {
                    value.is_null() || value.is_string()
                }
                "transport.tls.grease"
                | "transport.tls.grease_sigalgs"
                | "transport.tls.permute_extensions" => value.is_null() || value.is_boolean(),
                "transport.connect_timeout_ms" | "transport.read_timeout_ms" => {
                    Option::<NonZeroU32>::deserialize(&value).is_ok()
                }
                "transport.tls.min_version" | "transport.tls.max_version" => {
                    value.is_null() || value.is_string() && TlsVersion::deserialize(&value).is_ok()
                }
                "transport.tls.cipher_suites.tls12"
                | "transport.tls.cipher_suites.tls13"
                | "transport.tls.curves"
                | "transport.tls.sigalgs"
                | "transport.tls.key_shares"
                | "transport.tls.certificate_compression"
                | "transport.tls.extension_order" => value
                    .as_array()
                    .is_some_and(|array| array.iter().all(Value::is_string)),
                _ => return Err(M::Error::custom(format!("unknown field {path}"))),
            };
            if !valid {
                return Err(M::Error::custom(format!("invalid value at {path}")));
            }
            self.target[key] = value;
        }
        Ok(())
    }
}

impl<'de> serde::de::DeserializeSeed<'de> for Overlay<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<(), D::Error> {
        de.deserialize_map(self)
    }
}

/// Never use the effective snapshot as an overlay source: a new Profile
/// may replace or remove the preset while inheriting explicit Browser values.
#[derive(Default)]
struct Frozen {
    explicit: Value,
    effective: Settings,
    profiles: presets::Catalog,
}

#[derive(Clone, Default)]
pub struct TransportConfig(Arc<Frozen>);

impl TransportConfig {
    pub fn capabilities(&self) -> Value {
        use capabilities::{EXTENSIONS, GROUPS, PROXY_SCHEMES, TLS13_CIPHERS, names};
        use serde_json::json;
        let groups = names(GROUPS).collect::<Vec<_>>();
        json!({
            "proxy_schemes": PROXY_SCHEMES,
            "timeout_fields": ["connect_timeout_ms", "read_timeout_ms"],
            "tls_versions": ["1.2", "1.3"],
            "tls_profiles": self.0.profiles.names(),
            "tls_fields": [
                "min_version", "max_version", "ca_pem", "cipher_suites", "curves", "sigalgs",
                "key_shares", "extension_order", "permute_extensions", "certificate_compression",
                "grease_sigalgs", "grease"
            ],
            "cipher_suites": {"tls12": policy::TLS12_CIPHERS, "tls13": names(TLS13_CIPHERS).collect::<Vec<_>>()},
            "curves": groups,
            "key_shares": groups,
            "sigalgs": policy::signatures().collect::<Vec<_>>(),
            "certificate_compression": policy::CERTIFICATE_COMPRESSION,
            "extension_order": names(EXTENSIONS).collect::<Vec<_>>(),
            "defaults": {},
            "notes": {
                "extension_order": "prioritizes existing extensions only; cannot be combined with permute_extensions=true",
                "certificate_compression": "TLS 1.3 certificate messages only; independent of HTTP content encoding",
                "sigalgs": "ML-DSA requires TLS 1.3; RSA PKCS#1 handshake signatures require TLS 1.2",
                "key_shares": "must be an ordered subsequence of curves and require TLS 1.3",
                "cipher_suites": "TLS 1.2 and TLS 1.3 lists are independent; an empty list restores backend defaults for that version"
            }
        })
    }

    pub fn with_profiles(json: &str) -> Result<Self> {
        let profiles = presets::Catalog::parse(json)?;
        Ok(Self(Arc::new(Frozen {
            explicit: Value::Object(Default::default()),
            effective: Settings::default(),
            profiles,
        })))
    }

    pub fn with_patch(&self, patch: &str) -> Result<Self> {
        let mut explicit = self.0.explicit.clone();
        let mut input = serde_json::Deserializer::from_str(patch);
        input.deserialize_map(Overlay {
            target: &mut explicit,
            path: "transport",
        })?;
        input.end()?;
        if explicit == self.0.explicit {
            return Ok(self.clone());
        }
        let resolved = self.0.profiles.resolve(&explicit)?;
        let mut effective = Settings::deserialize(resolved)?;
        policy::validate(&effective)?;
        let previous = &self.0.effective;
        effective.route = if effective.proxy == previous.proxy {
            previous.route.clone()
        } else {
            effective.proxy.as_deref().map(client::proxy).transpose()?
        };
        effective.tls.roots = if effective.tls.ca_pem == previous.tls.ca_pem {
            previous.tls.roots.clone()
        } else {
            effective
                .tls
                .ca_pem
                .as_deref()
                .map(client::trust_roots)
                .transpose()?
        };
        Ok(Self(Arc::new(Frozen {
            explicit,
            effective,
            profiles: self.0.profiles.clone(),
        })))
    }

    pub fn json(&self) -> Result<String> {
        let mut value = serde_json::to_value(&self.0.effective)?;
        compact(&mut value);
        Ok(serde_json::to_string(&value)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> TransportConfig {
        TransportConfig::with_profiles(include_str!("../../../pyv8c/tls_profiles.json")).unwrap()
    }

    #[test]
    fn custom_clienthello_options_build_a_wreq_client() {
        let config = TransportConfig::default()
            .with_patch(
                r#"{"tls":{"min_version":"1.3","max_version":"1.3","cipher_suites":{"tls12":["ECDHE-RSA-AES128-GCM-SHA256"],"tls13":["TLS_AES_128_GCM_SHA256","TLS_CHACHA20_POLY1305_SHA256"]},"curves":["P-256","X25519"],"sigalgs":["rsa_pss_rsae_sha256","ecdsa_secp256r1_sha256"],"key_shares":["P-256"],"extension_order":["supported_groups","signature_algorithms","application_layer_protocol_negotiation"],"grease":false}}"#,
            )
            .unwrap();
        let _client = config.client().unwrap();
        let tls12 = TransportConfig::default()
            .with_patch(
                r#"{"tls":{"min_version":"1.2","max_version":"1.2","cipher_suites":{"tls12":["ECDHE-RSA-AES128-GCM-SHA256"],"tls13":[]}}}"#,
            )
            .unwrap();
        let _client = tls12.client().unwrap();
    }

    #[test]
    fn chrome_profiles_fill_defaults_and_keep_explicit_overrides() {
        let profile = catalog()
            .with_patch(r#"{"tls_profile":"chrome145"}"#)
            .unwrap();
        let value: Value = serde_json::from_str(&profile.json().unwrap()).unwrap();
        assert_eq!(value["tls_profile"], "chrome145");
        assert_eq!(value["tls"]["curves"][0], "X25519MLKEM768");
        assert_eq!(value["tls"]["grease"], true);

        let overridden = catalog()
            .with_patch(r#"{"tls_profile":"chrome154","tls":{"curves":["P-256"],"grease":false}}"#)
            .unwrap();
        let value: Value = serde_json::from_str(&overridden.json().unwrap()).unwrap();
        assert_eq!(value["tls_profile"], "chrome154");
        assert_eq!(value["tls"]["curves"], serde_json::json!(["P-256"]));
        assert_eq!(value["tls"]["grease"], false);
    }

    #[test]
    fn presets_do_not_overwrite_resets_or_leak_into_explicit_input() -> Result<()> {
        let browser = catalog().with_patch(
            r#"{"tls_profile":"chrome145","tls":{"grease":false,"curves":["P-256"]}}"#,
        )?;
        let unchanged = browser.with_patch(r#"{"tls":{"cipher_suites":{}}}"#)?;
        assert!(Arc::ptr_eq(&unchanged.0, &browser.0));
        let plain = browser.with_patch(r#"{"tls_profile":null}"#)?;
        assert_eq!(
            serde_json::from_str::<Value>(&plain.json()?)?,
            serde_json::json!({"tls":{"grease":false,"curves":["P-256"]}})
        );
        let reset = browser.with_patch(
            r#"{"tls_profile":"chrome154","tls":{"grease":null,"curves":[],"cipher_suites":{"tls13":[]}}}"#,
        )?;
        let value: Value = serde_json::from_str(&reset.json()?)?;
        assert!(value["tls"]["curves"].is_null());
        assert!(value["tls"]["grease"].is_null());
        assert!(value["tls"]["cipher_suites"]["tls13"].is_null());
        assert!(value["tls"]["cipher_suites"]["tls12"].is_array());
        Ok(())
    }

    #[test]
    fn protocol_limits_filter_only_preset_suites() -> Result<()> {
        let tls13 = catalog()
            .with_patch(r#"{"tls":{"cipher_suites":{"tls13":["TLS_AES_128_GCM_SHA256"]}}}"#)?;
        let _client = tls13.client()?;
        let patch = r#"{"tls_profile":"chrome154","tls":{"max_version":"1.2"}}"#;
        let tls12 = catalog().with_patch(patch)?;
        let value: Value = serde_json::from_str(&tls12.json()?)?;
        assert!(value["tls"]["cipher_suites"]["tls13"].is_null());
        assert!(value["tls"]["certificate_compression"].is_null());
        assert!(
            !tls12
                .0
                .effective
                .tls
                .sigalgs
                .iter()
                .any(|name| policy::ML_DSA.contains(&name.as_str()))
        );
        for invalid in [
            r#"{"tls":{"sigalgs":["mldsa65"]}}"#,
            r#"{"tls":{"certificate_compression":["brotli"]}}"#,
        ] {
            assert!(tls12.with_patch(invalid).is_err(), "accepted {invalid}");
        }
        let _client = tls12.client()?;
        let before = tls13.json()?;
        for (invalid, field) in [
            (patch, "transport.tls.cipher_suites.tls13"),
            (
                r#"{"tls":{"certificate_compression":["unknown"]}}"#,
                "transport.tls.certificate_compression",
            ),
            (
                r#"{"tls":{"certificate_compression":["brotli","brotli"]}}"#,
                "transport.tls.certificate_compression",
            ),
            (
                r#"{"tls":{"curves":[],"curves":[]}}"#,
                "transport.tls.curves",
            ),
            (
                r#"{"tls":{"cipher_suites":{"tls13":null}}}"#,
                "transport.tls.cipher_suites.tls13",
            ),
        ] {
            let err = tls13.with_patch(invalid).err().expect("invalid patch");
            assert!(err.to_string().contains(field), "{err}");
        }
        assert_eq!(tls13.json()?, before);
        Ok(())
    }
}
