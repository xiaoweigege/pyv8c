//! Resolve inheritance, constructor shapes and the contiguous member range of each interface.
use super::{
    Builder,
    capability::{ANCHORS, constructor},
};
use crate::{
    Interface,
    definition::Definition,
    definition::Site,
    exposure::{Realm, Shape},
    view::Receiver,
};
use anyhow::{Context, Result, ensure};
use std::collections::{BTreeMap, HashMap};

fn anchors(ids: &HashMap<&str, u16>, rows: &[Interface]) -> Result<super::Anchors> {
    let mut result = [0; ANCHORS.len()];
    for (id, name) in result.iter_mut().zip(ANCHORS) {
        *id = *ids
            .get(name)
            .with_context(|| format!("missing anchor {name}"))?;
    }
    for (child, parent) in [
        ("Window", "WindowProperties"),
        ("WindowProperties", "EventTarget"),
        ("Node", "EventTarget"),
        ("Document", "Node"),
        ("Element", "Node"),
        ("HTMLElement", "Element"),
        ("HTMLDivElement", "HTMLElement"),
        ("HTMLScriptElement", "HTMLElement"),
        ("HTMLIFrameElement", "HTMLElement"),
        ("Text", "CharacterData"),
        ("Comment", "CharacterData"),
        ("CharacterData", "Node"),
    ] {
        ensure!(
            rows[*ids.get(child).context("missing child")? as usize].parent as u16
                == *ids
                    .get(parent)
                    .with_context(|| format!("missing {parent}"))?,
            "invalid inheritance: {child} -> {parent}"
        );
    }
    for root in ["EventTarget", "Location", "Event"] {
        ensure!(rows[ids[root] as usize].parent == -1, "invalid root {root}");
    }
    Ok(result)
}

pub(super) struct InterfaceTable {
    pub(super) interfaces: Vec<Interface>,
    pub(super) by_name: Vec<u16>,
    pub(super) template_rows: Vec<u16>,
    pub(super) anchors: super::Anchors,
}

impl Builder {
    pub(super) fn interfaces(
        &mut self,
        definitions: &BTreeMap<&str, &Definition>,
        realm: &Realm,
    ) -> Result<InterfaceTable> {
        let window = realm
            .interfaces
            .get("Window")
            .context("missing Window interface")?
            .link(definitions, "Window", "Window")?;
        let globals = window.sites[Site::Instance as usize]
            .iter()
            .map(|row| (row.key, row.desc))
            .collect::<HashMap<_, _>>();
        let mut ordered = Vec::new();
        let mut ids = HashMap::new();
        ensure!(realm.interfaces.len() <= 32768, "too many interfaces");
        for name in realm.interfaces.keys() {
            let mut chain = Vec::new();
            let mut current = name.as_str();
            while !ids.contains_key(current) {
                ensure!(
                    chain.len() < 256 && realm.interfaces.contains_key(current),
                    "missing or cyclic parent {current}"
                );
                let item = definitions.get(current).context("missing definition")?;
                chain.push(current);
                if let Some(parent) = item.parent.as_deref() {
                    current = parent
                } else {
                    break;
                }
            }
            for owner in chain.into_iter().rev() {
                ids.insert(owner, ordered.len() as u16);
                ordered.push(owner)
            }
        }

        let mut interfaces: Vec<Interface> = Vec::with_capacity(ordered.len());
        let mut template_rows = Vec::new();
        for owner in ordered {
            let definition = definitions[owner];
            let surface = &realm.interfaces[owner];
            let local;
            let linked = if owner == "Window" {
                &window
            } else {
                local = surface.link(definitions, owner, "Window")?;
                &local
            };
            let parent = definition
                .parent
                .as_deref()
                .map_or(-1, |name| ids[name] as i16);
            let (flags, length, callback, prototype_flags, shape) =
                if definition.object.shape == "prototype_only" {
                    ensure!(surface.prototype_only, "expected prototype only");
                    (0, 0, 0, 7, 0)
                } else {
                    let desc = globals
                        .get(owner)
                        .with_context(|| format!("missing global {owner}"))?;
                    let flags = desc.flags;
                    if definition.object.shape == "namespace" {
                        ensure!(
                            desc.shape == Shape::Data && parent == -1,
                            "invalid namespace"
                        );
                        (flags, 0, 0, 0, 0)
                    } else {
                        ensure!(
                            !surface.prototype_only
                                && matches!(
                                    definition.kind.as_str(),
                                    "interface" | "callback_interface"
                                ),
                            "invalid constructor {owner}"
                        );
                        let Shape::Function(length, _) = desc.shape else {
                            anyhow::bail!("invalid constructor {owner}")
                        };
                        let length = u8::try_from(length)?;
                        let constructible = owner != "EventTarget"
                            && !definition.constructors.is_empty()
                            && definition.object.length == Some(length as u32);
                        let no_prototype = definition.kind == "callback_interface";
                        let prototype = linked.sites[Site::Interface as usize]
                            .iter()
                            .find(|row| row.key == "prototype");
                        ensure!(
                            no_prototype == prototype.is_none(),
                            "constructor prototype shape conflicts with IDL for {owner}"
                        );
                        let prototype_flags = prototype
                            .map(|row| row.desc.flags)
                            .or(definition.object.prototype_flags)
                            .unwrap_or(0);
                        ensure!(
                            no_prototype || matches!(prototype_flags, 6 | 7),
                            "unsupported constructor prototype flags for {owner}: {prototype_flags}"
                        );
                        (
                            flags,
                            length,
                            constructor(owner).unwrap_or(if constructible {
                                super::capability::UNSUPPORTED
                            } else {
                                0
                            }),
                            prototype_flags,
                            u8::from(no_prototype),
                        )
                    }
                };
            let name = self.offset(owner)?;
            let first = self.members.len();
            self.install_members(definition, linked, &ids)?;
            let install = super::installation::prepare(
                owner,
                definition.kind == "namespace",
                callback,
                (parent >= 0).then(|| &interfaces[parent as usize]),
                &self.members[first..],
                &mut template_rows,
            )?;
            interfaces.push(Interface {
                name,
                first: first as u32,
                count: install.count,
                phase: install.phase,
                target: install.target,
                template_policy: install.template_policy,
                template_first: install.template_first,
                template_count: install.template_count,
                prototype_start: install.prototype_start,
                prototype_count: install.prototype_count,
                receiver: Receiver::for_interface(owner),
                parent,
                constructor: callback,
                flags,
                length,
                prototype_flags,
                shape,
            });
        }
        let anchors = anchors(&ids, &interfaces)?;
        super::installation::defer_leaves(&mut interfaces, &self.members, &self.objects, &anchors);
        // BTreeMap order gives a compact lookup index without copying interface names.
        let by_name = realm
            .interfaces
            .keys()
            .map(|name| ids[name.as_str()])
            .collect();
        Ok(InterfaceTable {
            by_name,
            anchors,
            interfaces,
            template_rows,
        })
    }
}
