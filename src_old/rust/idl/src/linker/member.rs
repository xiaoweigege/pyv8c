//! Lower visible properties in reflection order, preserving sites and descriptor flags.
use super::{
    Builder,
    capability::{GLOBALS, REQUIRED, optional_reference},
};
use crate::{
    Global, Member,
    definition::{Definition, Install, Key, Site},
    environment,
    exposure::{LinkedSurface, Row, Shape},
    view::{AdapterKind, CallTarget, Destination, Fixed, Kind, Receiver},
};
use anyhow::{Context, Result, bail, ensure};
use std::collections::{HashMap, HashSet};

impl Receiver {
    pub(super) fn for_interface(owner: &str) -> Self {
        match owner {
            "Window" => Self::Window,
            "Node" => Self::Node,
            "Document" => Self::Document,
            "Element" => Self::Element,
            "HTMLScriptElement" => Self::Script,
            "HTMLIFrameElement" => Self::Frame,
            "HTMLElement" => Self::Html,
            "HTMLDivElement" => Self::Div,
            "Text" => Self::Text,
            "Comment" => Self::Comment,
            "DOMImplementation" => Self::DOMImplementation,
            "DOMTokenList" => Self::DOMTokenList,
            "NodeList" => Self::NodeList,
            "HTMLCollection" => Self::HTMLCollection,
            "CharacterData" => Self::CharacterData,
            "EventTarget" => Self::EventTarget,
            "Event" => Self::Event,
            "PromiseRejectionEvent" => Self::Rejection,
            "Response" => Self::Response,
            "AbortSignal" => Self::AbortSignal,
            "AbortController" => Self::AbortController,
            "MutationObserver" => Self::Observer,
            "Navigator" => Self::Navigator,
            "Screen" => Self::Screen,
            "Performance" => Self::Performance,
            "History" => Self::History,
            "Location" => Self::Location,
            "ScreenOrientation" => Self::Orientation,
            "Permissions" => Self::Permissions,
            "Clipboard" => Self::Clipboard,
            _ => Self::Signature,
        }
    }
}

impl Builder {
    pub(super) fn install_members(
        &mut self,
        definition: &Definition,
        surface: &LinkedSurface<'_>,
        ids: &HashMap<&str, u16>,
    ) -> Result<()> {
        let owner = definition.name.as_str();
        let receiver = Receiver::for_interface(owner);
        let namespace = definition.kind == "namespace";
        let mut required = REQUIRED
            .iter()
            .filter_map(|(interface, key)| (*interface == owner).then_some(*key))
            .collect::<HashSet<_>>();
        let mut constants = HashMap::new();
        for (site, entries) in [Site::Interface, Site::Prototype, Site::Instance]
            .into_iter()
            .zip(&surface.sites)
        {
            for &Row {
                key: property,
                desc,
                property: candidate,
            } in entries
            {
                let Some(p) = candidate else {
                    ensure!(
                        site == Site::Instance
                            || site == Site::Interface
                                && matches!(property, "name" | "length" | "prototype"),
                        "unknown property {owner}.{property}"
                    );
                    continue;
                };
                let key = match &p.key {
                    Key::Name(s) => s.as_str(),
                    Key::Symbol { symbol } => symbol.as_str(),
                };
                let declaration = p.member.map(|i| &definition.members[i]);
                let flags = desc.flags;
                ensure!(flags == p.flags, "flag mismatch {owner}.{key}");
                // The Host installs locked Location properties. The linker publishes both constant sites from one row.
                if matches!(p.install, Install::ObjectIntrinsic | Install::Undefined) {
                    continue;
                }
                if p.install == Install::Constant
                    && definition.kind == "interface"
                    && p.site == Site::Interface
                {
                    constants.insert(key, desc);
                    continue;
                }
                if owner == "Window" && site == Site::Instance {
                    if let Some((index, &(_, setter))) = GLOBALS
                        .iter()
                        .enumerate()
                        .find(|(_, (name, _))| *name == key)
                    {
                        ensure!(
                            desc.shape == Shape::Accessor(true, setter),
                            "invalid global {key}"
                        );
                        let name = self.offset(key)?;
                        self.globals.push(Global {
                            name,
                            key: index as u8,
                            flags,
                            setter: u8::from(setter),
                            reserved: 0,
                        });
                        continue;
                    }
                    ensure!(!ids.contains_key(key), "conflicting global {key}");
                }
                ensure!(
                    !namespace || site == Site::Interface,
                    "invalid namespace member"
                );
                let mut row = Member {
                    name: 0,
                    value: 0,
                    callback: 0,
                    setter: 0,
                    kind: Kind::Attribute,
                    destination: match p.site {
                        Site::Interface if namespace => Destination::Namespace,
                        Site::Interface => Destination::Interface,
                        Site::Prototype => Destination::Prototype,
                        Site::Instance => Destination::Instance,
                    },
                    flags,
                    fixed: Fixed::None,
                    unscopable: u8::from(p.unscopable),
                    receiver: if site == Site::Interface {
                        Receiver::Static
                    } else {
                        receiver
                    },
                    target: CallTarget::Absent,
                    set_target: CallTarget::Absent,
                    adapter: AdapterKind::Unused,
                };
                let policy = if p.promise {
                    CallTarget::PromisePolicy
                } else {
                    CallTarget::Policy
                };
                let setting = environment::lookup(owner, key);
                match p.install {
                    Install::Constructor => row.kind = Kind::ConstructorSlot,
                    Install::Alias | Install::ArrayIntrinsic
                        if matches!(p.key, Key::Symbol { .. }) =>
                    {
                        row.kind = if key == "iterator" {
                            Kind::Iterator
                        } else {
                            Kind::AsyncIterator
                        };
                        row.target = if p.install == Install::ArrayIntrinsic {
                            CallTarget::ArrayIntrinsic
                        } else {
                            CallTarget::Alias
                        };
                        let method = p
                            .alias_of
                            .as_ref()
                            .or(p.function_name.as_ref())
                            .context("iterator method")?;
                        ensure!(
                            desc.shape == Shape::Function(0, Some(method))
                                && (p.install == Install::ArrayIntrinsic
                                    || surface.sites[Site::Prototype as usize]
                                        .iter()
                                        .any(|row| row.key == method
                                            && matches!(row.desc.shape, Shape::Function(0, _)))),
                            "invalid iterator {owner}.{method}"
                        );
                        row.value = self.offset(method)?;
                    }
                    Install::Unscopables => row.kind = Kind::Unscopables,
                    Install::ToStringTag => row.kind = Kind::ToStringTag,
                    Install::Constant => {
                        ensure!(
                            site != Site::Instance
                                && desc.shape == Shape::Data
                                && (site == Site::Interface || constants.remove(key) == Some(desc)),
                            "invalid constant {owner}.{key}"
                        );
                        let literal = declaration
                            .and_then(|member| member.value.as_deref())
                            .context("missing constant")?;
                        let number = if let Some(hex) = literal.strip_prefix("0x") {
                            i64::from_str_radix(hex, 16)?
                        } else {
                            literal.parse()?
                        };
                        ensure!(
                            (i32::MIN as i64..=u32::MAX as i64).contains(&number),
                            "invalid constant {literal}"
                        );
                        row.kind = Kind::Constant;
                        if site == Site::Prototype {
                            row.destination = Destination::Both;
                        }
                        row.value = number as u32;
                    }
                    Install::Accessor => {
                        ensure!(
                            desc.shape == Shape::Accessor(true, p.setter == Some(true)),
                            "invalid accessor {owner}.{key}"
                        );
                        row.callback = super::capability::UNSUPPORTED;
                        if p.setter == Some(true) {
                            row.setter = super::capability::UNSUPPORTED;
                        }
                        row.fixed = declaration.map_or(Fixed::None, |m| m.result.fixed());
                        row.target = policy;
                        if row.setter != 0 {
                            row.set_target = if owner == "Window"
                                && setting.is_some()
                                && declaration.is_some_and(|m| {
                                    m.extended_attributes
                                        .iter()
                                        .any(|attr| attr == "Replaceable")
                                }) {
                                CallTarget::ReplaceReference
                            } else {
                                CallTarget::Policy
                            };
                        }
                    }
                    Install::Method | Install::ArrayIntrinsic => {
                        let length = p.length.context("method length")?;
                        ensure!(
                            matches!(desc.shape, Shape::Function(n,_) if n==length),
                            "invalid method {owner}.{key}"
                        );
                        row.kind = Kind::Operation;
                        row.target = if p.install == Install::ArrayIntrinsic {
                            CallTarget::ArrayIntrinsic
                        } else {
                            policy
                        };
                        row.value = length;
                        row.callback = super::capability::UNSUPPORTED;
                    }
                    _ => bail!("unsupported property {owner}.{key}"),
                }
                // Static and prototype operations can share a name (Response.json).
                // The trusted member registry only describes prototype/instance slots.
                if p.site != Site::Interface {
                    self.bind_member(owner, key, p.site, declaration, ids, &mut row)?;
                    required.remove(key);
                }
                if let Some(index) = setting {
                    environment::check_member(index, &row)?;
                    self.setting_ids
                        .push((index, 2 * self.members.len() as u32));
                }
                row.name = self.offset(key)?;
                self.members.push(row);
            }
        }
        ensure!(constants.is_empty(), "unpaired constants on {owner}");
        ensure!(
            required
                .iter()
                .all(|key| optional_reference(owner, key, ids)),
            "missing capabilities {owner}: {required:?}"
        );
        Ok(())
    }
}
