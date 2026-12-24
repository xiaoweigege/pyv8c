//! Strict, immutable TLS profile data loaded once for each Browser.
use super::{Overlay, Settings, policy};
use anyhow::{Context, Result, ensure};
use serde::{
    Deserialize, Deserializer,
    de::{DeserializeSeed, Error as DeError, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, HashSet},
    fmt,
};

const MAX_BYTES: usize = 1 << 20;
const MAX_PROFILES: usize = 256;

struct Preset {
    tls: Value,
    bind_to_roots: bool,
}

#[derive(Default)]
pub(super) struct Catalog {
    profiles: BTreeMap<String, Preset>,
}

impl Catalog {
    pub(super) fn parse(text: &str) -> Result<Self> {
        ensure!(
            text.len() <= MAX_BYTES,
            "transport TLS profile file exceeds 1 MiB"
        );
        let mut deserializer = serde_json::Deserializer::from_str(text);
        let UniqueValue(root) = UniqueValue::deserialize(&mut deserializer)
            .context("invalid transport TLS profile JSON")?;
        deserializer
            .end()
            .context("invalid trailing data in transport TLS profile file")?;

        let root = object(&root, "tls_profiles")?;
        exact_keys(root, &["schema_version", "profiles"], "tls_profiles")?;
        ensure!(
            root.get("schema_version").and_then(Value::as_u64) == Some(1),
            "tls_profiles.schema_version must be 1"
        );
        let profiles = object(
            root.get("profiles")
                .context("missing tls_profiles.profiles")?,
            "tls_profiles.profiles",
        )?;
        ensure!(
            !profiles.is_empty(),
            "tls_profiles.profiles cannot be empty"
        );
        ensure!(
            profiles.len() <= MAX_PROFILES,
            "tls_profiles.profiles exceeds 256 entries"
        );

        let mut output = BTreeMap::new();
        for (name, profile) in profiles {
            ensure!(
                valid_name(name),
                "invalid tls_profiles.profiles.{name} profile name"
            );
            let path = format!("tls_profiles.profiles.{name}");
            let profile = object(profile, &path)?;
            exact_keys(profile, &["metadata", "tls", "trust_anchors_scope"], &path)?;
            validate_metadata(
                profile
                    .get("metadata")
                    .context(format!("missing {path}.metadata"))?,
                &format!("{path}.metadata"),
            )?;
            let tls = object(
                profile.get("tls").context(format!("missing {path}.tls"))?,
                &format!("{path}.tls"),
            )?;
            ensure!(!tls.is_empty(), "{path}.tls cannot be empty");

            // Reuse transport input validation so file profiles and API patches
            // have exactly the same leaf types, field names, and policy rules.
            let text = Value::Object(tls.clone()).to_string();
            let mut normalized = Value::Object(Map::new());
            let mut input = serde_json::Deserializer::from_str(&text);
            Overlay {
                target: &mut normalized,
                path: "transport.tls",
            }
            .deserialize(&mut input)
            .with_context(|| format!("invalid {path}.tls settings"))?;
            input.end().context("invalid trailing TLS profile data")?;
            let mut value = Map::new();
            value.insert("tls".to_owned(), normalized.clone());
            let mut checked: Settings = serde_json::from_value(Value::Object(value))
                .with_context(|| format!("invalid {path}.tls settings"))?;
            policy::validate_and_normalize(&mut checked)
                .with_context(|| format!("invalid {path}.tls settings"))?;
            let scope = profile.get("trust_anchors_scope");
            ensure!(
                scope.is_none() || checked.tls.trust_anchors.is_some(),
                "{path}.trust_anchors_scope requires tls.trust_anchors"
            );
            let bind_to_roots = match scope.map(Value::as_str) {
                None | Some(Some("independent")) => false,
                Some(Some("profile_roots")) => true,
                _ => {
                    anyhow::bail!("{path}.trust_anchors_scope must be independent or profile_roots")
                }
            };
            output.insert(
                name.clone(),
                Preset {
                    tls: normalized,
                    bind_to_roots,
                },
            );
        }
        Ok(Self { profiles: output })
    }

    pub(super) fn names(&self) -> Vec<&str> {
        self.profiles.keys().map(String::as_str).collect()
    }

    /// Resolve a sparse transport patch. Profile leaves supply defaults; explicit
    /// values win recursively, including empty arrays, null resets, and false.
    pub(super) fn resolve(&self, explicit: &Value) -> Result<Value> {
        let Some(name) = explicit.get("tls_profile").and_then(Value::as_str) else {
            return Ok(explicit.clone());
        };
        let profile = self
            .profiles
            .get(name)
            .with_context(|| format!("unsupported transport.tls_profile: {name}"))?;
        let mut resolved = Value::Object(Map::from_iter([("tls".to_owned(), profile.tls.clone())]));
        merge(&mut resolved, explicit);
        let Some(patch) = explicit.get("tls") else {
            return Ok(resolved);
        };
        let Some(tls) = resolved.get_mut("tls").and_then(Value::as_object_mut) else {
            return Ok(resolved);
        };
        // Drop dependent preset defaults, never silently remove explicit settings.
        if profile.bind_to_roots
            && patch.get("trust_anchors").is_none()
            && tls.get("ca_pem").and_then(Value::as_str)
                != profile.tls.get("ca_pem").and_then(Value::as_str)
        {
            // Only IDs bound to this preset's CA bundle depend on its replacement.
            tls.remove("trust_anchors");
        }
        if patch.get("alps_protocols").is_none()
            && let Some(protocols) = patch.get("alpn_protocols").and_then(Value::as_array)
            && let Some(alps) = tls.get_mut("alps_protocols").and_then(Value::as_array_mut)
        {
            alps.retain(|protocol| protocols.contains(protocol));
        }
        for (field, reset) in [
            ("permute_extensions", patch.get("extension_order").is_some()),
            (
                "grease_sigalgs",
                patch
                    .get("grease")
                    .is_some_and(|v| v.as_bool() != Some(true)),
            ),
            (
                "alps_use_new_codepoint",
                tls.get("alps_protocols")
                    .and_then(Value::as_array)
                    .is_some_and(Vec::is_empty),
            ),
            (
                "psk_skip_session_ticket",
                patch
                    .get("pre_shared_key")
                    .is_some_and(|v| v.as_bool() != Some(true)),
            ),
        ] {
            if reset && patch.get(field).is_none() {
                tls.remove(field);
            }
        }
        if patch.get("max_version").and_then(Value::as_str) == Some("1.2") {
            if patch.get("sigalgs").is_none()
                && let Some(sigalgs) = tls.get_mut("sigalgs").and_then(Value::as_array_mut)
            {
                sigalgs.retain(|name| {
                    !name
                        .as_str()
                        .is_some_and(|name| policy::ML_DSA.contains(&name))
                });
            }
            for field in [
                "certificate_compression",
                "key_shares",
                "alps_protocols",
                "alps_use_new_codepoint",
                "ech_grease",
                "delegated_credentials",
                "trust_anchors",
                "server_padding",
            ] {
                if patch.get(field).is_none() {
                    tls.remove(field);
                }
            }
            if patch.pointer("/cipher_suites/tls13").is_none()
                && let Some(suites) = tls.get_mut("cipher_suites").and_then(Value::as_object_mut)
            {
                suites.remove("tls13");
            }
        }
        Ok(resolved)
    }
}

fn object<'a>(value: &'a Value, path: &str) -> Result<&'a Map<String, Value>> {
    value
        .as_object()
        .with_context(|| format!("{path} must be an object"))
}

fn exact_keys(object: &Map<String, Value>, allowed: &[&str], path: &str) -> Result<()> {
    for key in object.keys() {
        ensure!(
            allowed.contains(&key.as_str()),
            "unknown field {path}.{key}"
        );
    }
    Ok(())
}

fn validate_metadata(value: &Value, path: &str) -> Result<()> {
    let metadata = object(value, path)?;
    exact_keys(metadata, &["browser", "version", "source"], path)?;
    for key in ["browser", "version"] {
        ensure!(
            metadata
                .get(key)
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty()),
            "{path}.{key} must be a non-empty string"
        );
    }
    if let Some(source) = metadata.get("source") {
        ensure!(
            source.as_str().is_some_and(|s| !s.is_empty()),
            "{path}.source must be a non-empty string"
        );
    }
    Ok(())
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

fn merge(target: &mut Value, patch: &Value) {
    match (target, patch) {
        (Value::Object(target), Value::Object(patch)) => {
            for (key, value) in patch {
                if let Some(existing) = target.get_mut(key) {
                    merge(existing, value);
                } else {
                    target.insert(key.clone(), value.clone());
                }
            }
        }
        (target, patch) => *target = patch.clone(),
    }
}

/// serde_json::Value accepts duplicate object keys. Profile input is user data,
/// so walk it through this deserializer first and reject ambiguity at every level.
struct UniqueValue(Value);

impl<'de> Deserialize<'de> for UniqueValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct UniqueVisitor;

        impl<'de> Visitor<'de> for UniqueVisitor {
            type Value = UniqueValue;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON value with unique object keys")
            }

            fn visit_unit<E: DeError>(self) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(Value::Null))
            }

            fn visit_bool<E: DeError>(self, value: bool) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(Value::Bool(value)))
            }

            fn visit_i64<E: DeError>(self, value: i64) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(Value::from(value)))
            }

            fn visit_u64<E: DeError>(self, value: u64) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(Value::from(value)))
            }

            fn visit_f64<E: DeError>(self, value: f64) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(Value::from(value)))
            }

            fn visit_str<E: DeError>(self, value: &str) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(Value::from(value)))
            }

            fn visit_string<E: DeError>(
                self,
                value: String,
            ) -> std::result::Result<Self::Value, E> {
                Ok(UniqueValue(Value::String(value)))
            }

            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut sequence: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut values = Vec::new();
                while let Some(value) = sequence.next_element::<UniqueValue>()? {
                    values.push(value.0);
                }
                Ok(UniqueValue(Value::Array(values)))
            }

            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut values = Map::new();
                let mut seen = HashSet::new();
                while let Some(key) = map.next_key::<String>()? {
                    if !seen.insert(key.clone()) {
                        return Err(A::Error::custom(format!("duplicate JSON key {key}")));
                    }
                    values.insert(key, map.next_value::<UniqueValue>()?.0);
                }
                Ok(UniqueValue(Value::Object(values)))
            }
        }

        deserializer.deserialize_any(UniqueVisitor)
    }
}
