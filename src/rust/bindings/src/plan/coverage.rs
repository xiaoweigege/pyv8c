//! Offline only. Derive a stable semantic identity from the final installation
//! record, not from slot numbers, source spelling or strings in the adapter.
use super::*;
use serde_json::{Value, json};
use std::{collections::BTreeMap, ffi::CStr};

fn route(slot: &Slot, interface: &str, key: &str) -> Result<&'static str> {
    Ok(match slot.kind {
        PLACEHOLDER => "unimplemented",
        ILLEGAL_CONSTRUCTOR => "illegal_constructor",
        REJECT_PROMISE => "unimplemented_promise",
        GLOBAL_THIS => "global_reference",
        NATIVE => "rust_value",
        DICTIONARY => "rust_dictionary",
        CALLBACK => "rust_effect",
        SERVICE if crate::environment::supports(interface, key) => "environment",
        SERVICE => "rust_service",
        other => bail!("unknown route {other}"),
    })
}

/// Counts callable actions separately from non-callable reflection records.
pub fn coverage(package: &IdlPackage) -> Result<Value> {
    let plan = link(package)?;
    let name = |offset: u32| {
        CStr::from_bytes_until_nul(&plan.strings[offset as usize..])
            .unwrap()
            .to_str()
            .unwrap()
    };
    let mut counts = BTreeMap::new();
    let mut actions = BTreeMap::new();
    let mut slots = HashSet::new();
    for (i, class) in plan.interfaces.iter().enumerate() {
        let owner = name(class.name);
        let mut add = |site: &str,
                       key: &str,
                       action: &str,
                       id: u32,
                       kind: &'static str,
                       alias: Option<&str>|
         -> Result<()> {
            let semantic = format!("Window:{owner}:{site}:{key}:{action}");
            let category = if id == ABSENT {
                kind
            } else {
                let slot = &plan.slots[id as usize];
                ensure!(
                    slots.insert(id) && slot.owner as usize == i && name(slot.member) == key,
                    "invalid slot for {semantic}"
                );
                route(slot, owner, key)?
            };
            *counts.entry(category).or_insert(0usize) += 1;
            let mut item = json!({"interface":owner,"site":site,"member":key,"action":action,"capability":category});
            if let Some(target) = alias {
                item["target"] = json!(target);
            }
            ensure!(
                actions.insert(semantic, item).is_none(),
                "duplicate semantic key"
            );
            Ok(())
        };
        if class.slot != ABSENT {
            add(
                "interface",
                "constructor",
                "construct",
                class.slot,
                "",
                None,
            )?;
        }
        for entry in &plan.members[class.first as usize..(class.first + class.count) as usize] {
            let site = match entry.site {
                s if s == Site::Interface as u32 => "interface",
                s if s == Site::Prototype as u32 => "prototype",
                s if s == Site::Instance as u32 => "instance",
                _ => bail!("invalid member site"),
            };
            let key = name(entry.name);
            let kind = entry.kind;
            if kind == Install::Accessor as u32 {
                add(site, key, "get", entry.slot, "", None)?;
                if entry.setter != ABSENT {
                    add(site, key, "set", entry.setter, "", None)?;
                }
            } else if kind == Install::Method as u32 {
                add(site, key, "call", entry.slot, "", None)?;
            } else if kind == Install::ArrayIntrinsic as u32
                || kind == Install::ObjectIntrinsic as u32
            {
                add(
                    site,
                    key,
                    "call",
                    ABSENT,
                    "v8_builtin",
                    Some(name(entry.value)),
                )?;
            } else if kind == Install::Alias as u32 {
                add(site, key, "alias", ABSENT, "alias", Some(name(entry.value)))?;
            } else {
                let action = match kind {
                    k if k == Install::Constant as u32 => "constant",
                    k if k == Install::Constructor as u32 => "constructor_reference",
                    k if k == Install::ToStringTag as u32 => "to_string_tag",
                    k if k == Install::Unscopables as u32 => "unscopables",
                    k if k == Install::Undefined as u32 => "undefined",
                    _ => bail!("invalid installation kind"),
                };
                add(site, key, action, ABSENT, "reflection", None)?;
            }
        }
    }
    ensure!(slots.len() == plan.slots.len(), "orphaned slots");
    Ok(
        json!({"format":"pyv8c-binding-coverage", "schema_version":1,
        "chromium_version":package.chromium_version(),"realm":"Window",
        "interfaces":plan.interfaces.len(),"installed_members":plan.members.len(),
        "slots":plan.slots.len(),"counts":counts,"actions":actions}),
    )
}
