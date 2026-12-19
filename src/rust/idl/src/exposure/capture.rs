use super::{
    Exposure,
    delta::{Baseline, Descriptor, Entry, Shape},
};
use crate::{IdlPackage, definition::Site};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use serde_json::json;
impl Descriptor<'_> {
    fn json(self) -> Value {
        let flags = self.flags;
        match self.shape {
            Shape::Data => json!(["data", flags]),
            Shape::Function(n, None) => json!(["function", flags, n]),
            Shape::Function(n, Some(name)) => json!(["function", flags, n, name]),
            Shape::Accessor(get, set) => json!(["accessor", flags, get, set]),
        }
    }
}

impl Exposure {
    /// Offline capture only. Check the persisted representation against the raw
    /// probe, including absent sites, empty arrays and the redundant global order.
    pub fn compact_capture(package: &IdlPackage, mut input: Value) -> Result<Value> {
        let raw = input["bindings"]["realms"].take();
        let mut realms = raw.clone();
        for realm in realms.as_array_mut().context("missing realms")? {
            realm
                .as_object_mut()
                .context("invalid realm")?
                .remove("global_order");
        }
        input["bindings"]["realms"] = realms;
        let mut env = Self::parse(&serde_json::to_vec(&input)?)?;
        let definitions = package.definitions()?;
        let bindings = &mut env.bindings;
        for realm in &mut bindings.realms {
            let root = realm.root()?;
            for (name, delta) in &mut realm.interfaces {
                let base = Baseline::new(&definitions, name, root)?;
                for (site, entries) in [
                    (Site::Interface, &mut delta.interface),
                    (Site::Prototype, &mut delta.prototype),
                    (Site::Instance, &mut delta.instance),
                ] {
                    for entry in entries.iter_mut().flatten() {
                        let Entry::Literal(key, d) = entry else {
                            anyhow::bail!("expected full observation")
                        };
                        if let Some(expected) = base.descriptor(site, key, base.property(site, key))
                            && Descriptor::literal(d) == Some(expected)
                        {
                            *entry = Entry::Reference(std::mem::take(key));
                        }
                    }
                }
            }
        }
        input["bindings"] = serde_json::to_value(bindings)?;
        let saved = Self::parse(&serde_json::to_vec(&input)?)?;
        ensure!(
            saved.observations(package)? == raw,
            "lossy environment capture"
        );
        Ok(input)
    }
    pub fn observations(&self, package: &IdlPackage) -> Result<Value> {
        let definitions = package.definitions()?;
        let realms = self.realms(package)?;
        ensure!(!realms.is_empty(), "missing observations");
        let mut output = Vec::new();
        for realm in realms {
            let root = realm.root()?;
            let mut value = serde_json::to_value(realm)?;
            for (name, surface) in &realm.interfaces {
                let linked = surface.link(&definitions, name, root)?;
                let fields = &mut value["interfaces"][name];
                for (key, rows) in ["interface", "prototype", "instance"]
                    .into_iter()
                    .zip(linked.sites)
                {
                    if !rows.is_empty() {
                        fields[key] = Value::Array(
                            rows.iter()
                                .map(|row| json!([row.key, row.desc.json()]))
                                .collect(),
                        );
                    }
                }
            }
            value["global_order"] = json!(
                realm.interfaces[root]
                    .instance
                    .iter()
                    .flatten()
                    .map(Entry::key)
                    .collect::<Vec<_>>()
            );
            output.push(value);
        }
        Ok(Value::Array(output))
    }
}
