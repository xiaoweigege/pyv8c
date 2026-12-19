//! Validate native routes against resolved member shapes and assign object slots.
use super::Builder;
use crate::{
    Member,
    definition::{Declaration, Site},
    view::{AdapterKind, CallTarget, Kind},
};
use anyhow::{Context, Result, ensure};
use std::collections::HashMap;

#[derive(PartialEq)]
enum ReferenceKind {
    Ordinary,
    Document,
    Replaceable,
}
enum Capability {
    Attribute(u16, u16),
    Operation(u16, u32),
    Reference(&'static str, ReferenceKind),
}
include!(concat!(env!("OUT_DIR"), "/capabilities.rs"));

pub(super) fn optional_reference(owner: &str, key: &str, ids: &HashMap<&str, u16>) -> bool {
    matches!(capability(owner, key), Some((_, Capability::Reference(target, _))) if !ids.contains_key(target))
}

impl Builder {
    pub(super) fn bind_member(
        &mut self,
        owner: &str,
        key: &str,
        actual: Site,
        declaration: Option<&Declaration>,
        ids: &HashMap<&str, u16>,
        row: &mut Member,
    ) -> Result<()> {
        let Some((site, target)) = capability(owner, key) else {
            return Ok(());
        };
        ensure!(actual == site, "site mismatch {owner}.{key}");
        match target {
            Capability::Operation(code, length) => {
                ensure!(
                    row.value == length
                        && row.kind == Kind::Operation
                        && matches!(row.target, CallTarget::Policy | CallTarget::PromisePolicy),
                    "operation mismatch {owner}.{key}: length={} kind={:?} target={:?} declaration={}",
                    row.value,
                    row.kind,
                    row.target,
                    declaration.is_some()
                );
                row.callback = code;
                row.target = CallTarget::Native;
                row.adapter = adapter_kind(code)?;
            }
            Capability::Attribute(get, set) => {
                ensure!(
                    row.kind == Kind::Attribute
                        && row.target == CallTarget::Policy
                        && declaration.is_some()
                        && (set == 0 || row.setter != 0),
                    "accessor mismatch {owner}.{key}"
                );
                row.callback = get;
                row.target = CallTarget::Native;
                row.adapter = adapter_kind(get)?;
                if set != 0 {
                    row.setter = set;
                    row.set_target = CallTarget::Native;
                    ensure!(
                        row.adapter == adapter_kind(set)?,
                        "getter/setter adapter mismatch {owner}.{key}"
                    );
                }
            }
            Capability::Reference(target, expected) => {
                let result = &declaration.context("missing reference declaration")?.result;
                let result = if expected == ReferenceKind::Document {
                    ensure!(result.kind == "nullable", "invalid nullable reference");
                    result.inner.as_deref().context("missing type")?
                } else {
                    result
                };
                ensure!(
                    row.kind == Kind::Attribute
                        && row.target == CallTarget::Policy
                        && result.kind == "named"
                        && result.name.as_deref() == Some(target)
                        && (row.setter != 0)
                            == (expected == ReferenceKind::Replaceable || target == "Location"),
                    "reference mismatch {owner}.{key}"
                );
                let id = *ids.get(target).context("missing reference target")?;
                let slot = self
                    .objects
                    .iter()
                    .position(|object| *object == id)
                    .unwrap_or_else(|| {
                        self.objects.push(id);
                        self.objects.len() - 1
                    });
                row.target = if expected == ReferenceKind::Document {
                    CallTarget::DocumentReference
                } else {
                    CallTarget::Reference
                };
                if row.setter != 0 {
                    row.set_target = if expected == ReferenceKind::Replaceable {
                        CallTarget::ReplaceReference
                    } else {
                        CallTarget::LockedStub
                    };
                }
                row.value = slot as u32;
                row.callback = 0;
            }
        }
        Ok(())
    }
}
