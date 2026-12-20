mod capture;
mod delta;

use anyhow::{Context, Result, ensure};
pub use delta::{Descriptor, Entry, LinkedSurface, Row, Shape, Surface};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Exposure {
    format: String,
    schema_version: u32,
    pub chromium_version: String,

    capture: Option<Value>,
    pub(crate) bindings: Bindings,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Bindings {
    pub idl_sha256: String,
    pub realms: Vec<Realm>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Realm {
    pub name: String,
    pub secure_context: bool,
    #[serde(default)]
    pub interfaces: BTreeMap<String, Surface>,
}
impl Exposure {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() <= crate::MAX_BYTES, "oversized exposure");
        let env: Self = serde_json::from_slice(bytes).context("Exposure")?;
        ensure!(
            env.format == "pyv8c-exposure" && env.schema_version == 1,
            "invalid exposure format"
        );
        if let Some(info) = &env.capture {
            ensure!(
                info["product"] == format!("Chrome/{}", env.chromium_version),
                "capture version mismatch"
            )
        };
        {
            let bindings = &env.bindings;
            let mut seen = HashSet::new();
            for realm in &bindings.realms {
                ensure!(seen.insert(&realm.name), "duplicate realm");
                let root = realm.root()?;
                ensure!(realm.interfaces.contains_key(root), "missing global");
            }
            ensure!(
                seen.iter().any(|name| name.as_str() == "Window"),
                "missing Window realm"
            );
        }
        Ok(env)
    }
}
