//! A name references the main-world descriptor at this exact site. Anything
//! not uniquely derivable (including non-IDL globals) stays literal.

use super::{Exposure, Realm};
use crate::{
    IdlPackage,
    definition::{Candidates, Definition, Install, Property, Site},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

type Definitions<'a> = BTreeMap<&'a str, &'a Definition>;
#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum Entry {
    Reference(String),
    Literal(String, Vec<Value>),
}

// Select the wire variant by JSON token. Untagged backtracking otherwise
// buffers every key, even when the plan is already cached.
impl<'de> Deserialize<'de> for Entry {
    fn deserialize<D: serde::Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        struct ReadEntry;
        impl<'de> serde::de::Visitor<'de> for ReadEntry {
            type Value = Entry;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a property name or [name, descriptor]")
            }
            fn visit_str<E>(self, key: &str) -> Result<Entry, E> {
                Ok(Entry::Reference(key.to_owned()))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, seq: A) -> Result<Entry, A::Error> {
                let pair = serde::de::value::SeqAccessDeserializer::new(seq);
                let (key, descriptor) = Deserialize::deserialize(pair)?;
                Ok(Entry::Literal(key, descriptor))
            }
        }
        input.deserialize_any(ReadEntry)
    }
}
#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Surface {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interface: Option<Vec<Entry>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prototype: Option<Vec<Entry>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instance: Option<Vec<Entry>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub prototype_only: bool,
}
impl Realm {
    pub(crate) fn root(&self) -> Result<&'static str> {
        match self.name.as_str() {
            "Window" => Ok("Window"),
            "DedicatedWorker" => Ok("DedicatedWorkerGlobalScope"),
            _ => anyhow::bail!("unknown realm {}", self.name),
        }
    }
}
pub(super) struct Baseline<'a> {
    definitions: &'a Definitions<'a>,
    owner: &'a Definition,
    global: bool,
    candidates: Candidates<'a>,
}
impl<'a> Baseline<'a> {
    pub(super) fn new(definitions: &'a Definitions<'a>, name: &str, root: &str) -> Result<Self> {
        let owner = definitions.get(name).context("unknown interface")?;
        Ok(Self {
            definitions,
            owner,
            global: name == root,
            candidates: owner.candidates()?,
        })
    }
    pub(super) fn descriptor(
        &self,
        site: Site,
        key: &'a str,
        property: Option<&'a Property>,
    ) -> Option<Descriptor<'a>> {
        use Shape::*;
        let owner = self.owner;
        if let Some(p) = property {
            let shape = match p.install {
                Install::Accessor => Accessor(p.getter?, p.setter?),
                Install::Constructor => Function(owner.object.length?, Some(&owner.name)),
                Install::Method | Install::ArrayIntrinsic | Install::ObjectIntrinsic => {
                    Function(p.length?, Some(p.function_name.as_deref()?))
                }
                Install::Alias => Function(0, Some(p.alias_of.as_deref()?)),
                Install::Constant
                | Install::Unscopables
                | Install::ToStringTag
                | Install::Undefined => Data,
            };
            return Some(Descriptor {
                flags: p.flags,
                shape,
            });
        }
        if site == Site::Interface
            && matches!(owner.object.shape.as_str(), "constructor" | "no_prototype")
        {
            let flags = match key {
                "length" | "name" => 3,
                "prototype" => owner.object.prototype_flags?,
                _ => return None,
            };
            return Some(Descriptor { flags, shape: Data });
        }
        if self.global && site == Site::Instance {
            let object = &self.definitions.get(key)?.object;
            let shape = match object.shape.as_str() {
                "constructor" | "no_prototype" => Function(object.length?, Some(key)),
                "namespace" => Data,
                _ => return None,
            };
            return Some(Descriptor {
                flags: object.global_flags?,
                shape,
            });
        }
        None
    }
    pub(super) fn property(&self, site: Site, key: &str) -> Option<&'a Property> {
        self.candidates.get(&(site, key.into())).copied()
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Shape<'a> {
    Data,
    Accessor(bool, bool),
    Function(u32, Option<&'a str>),
}
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Descriptor<'a> {
    pub flags: u8,
    pub shape: Shape<'a>,
}
impl<'a> Descriptor<'a> {
    pub(super) fn literal(d: &'a [Value]) -> Option<Self> {
        let flags = u8::try_from(d.get(1)?.as_u64()?).ok()?;
        let shape = match d.first()?.as_str()? {
            "data" if d.len() == 2 => Shape::Data,
            "accessor" if d.len() == 4 => Shape::Accessor(d[2].as_bool()?, d[3].as_bool()?),
            "function" if matches!(d.len(), 3 | 4) => Shape::Function(
                d[2].as_u64()?.try_into().ok()?,
                if d.len() == 4 {
                    Some(d[3].as_str()?)
                } else {
                    None
                },
            ),
            _ => return None,
        };
        Some(Self { flags, shape })
    }
}
impl Entry {
    pub fn key(&self) -> &str {
        match self {
            Self::Reference(s) | Self::Literal(s, _) => s,
        }
    }
}
pub(crate) struct Row<'a> {
    pub key: &'a str,
    pub property: Option<&'a Property>,
    pub desc: Descriptor<'a>,
}
// Scratch space is scoped to one interface. Neither the plan nor the cache
// retains references to the environment or to the decoded package.
pub(crate) struct LinkedSurface<'a> {
    pub sites: [Vec<Row<'a>>; 3],
}
impl Surface {
    pub(crate) fn link<'a>(
        &'a self,
        definitions: &'a Definitions<'a>,
        name: &str,
        root: &str,
    ) -> Result<LinkedSurface<'a>> {
        let mut linked = LinkedSurface {
            sites: [&self.interface, &self.prototype, &self.instance]
                .map(|entries| Vec::with_capacity(entries.as_ref().map_or(0, Vec::len))),
        };
        self.visit(definitions, name, root, |site, row| {
            linked.sites[site as usize].push(row)
        })?;
        Ok(linked)
    }
    pub(crate) fn visit<'a>(
        &'a self,
        definitions: &'a Definitions<'a>,
        name: &str,
        root: &str,
        mut emit: impl FnMut(Site, Row<'a>),
    ) -> Result<()> {
        let base = Baseline::new(definitions, name, root)?;
        ensure!(
            name != root || self.instance.as_ref().is_some_and(|v| !v.is_empty()),
            "empty global"
        );
        for (site, entries) in [
            (Site::Interface, &self.interface),
            (Site::Prototype, &self.prototype),
            (Site::Instance, &self.instance),
        ] {
            let Some(entries) = entries else { continue };
            let mut keys = std::collections::HashSet::with_capacity(entries.len());
            for entry in entries {
                let key = entry.key();
                ensure!(keys.insert(key), "duplicate property {name}.{key}");
                let property = base.property(site, key);
                let desc = match entry {
                    Entry::Literal(_, d) => Descriptor::literal(d)
                        .with_context(|| format!("invalid descriptor {name}.{key}"))?,
                    Entry::Reference(_) => base
                        .descriptor(site, key, property)
                        .with_context(|| format!("unknown reference {name}.{site:?}.{key}"))?,
                };
                ensure!(
                    desc.flags <= 7
                        && !matches!(desc.shape, Shape::Function(n, _) if n > i32::MAX as u32),
                    "invalid descriptor {name}.{key}"
                );
                emit(
                    site,
                    Row {
                        key,
                        property,
                        desc,
                    },
                );
            }
        }
        Ok(())
    }
}
impl Exposure {
    pub(crate) fn realms(&self, package: &IdlPackage) -> Result<&[Realm]> {
        ensure!(
            package.chromium == self.chromium_version,
            "exposure version mismatch"
        );
        let bindings = &self.bindings;
        ensure!(
            bindings.idl_sha256
                == format!(
                    "{:x}",
                    sha2::digest::Output::<sha2::Sha256>::from(package.digest)
                ),
            "IDL digest mismatch"
        );
        Ok(&bindings.realms)
    }
}
