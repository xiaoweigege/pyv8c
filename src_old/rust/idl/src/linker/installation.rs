//! Decide template reuse and which leaf constructors can be installed lazily.
use crate::{
    Interface, Member,
    view::{CallTarget, Destination, InstallPhase, Receiver, TemplatePolicy},
};
use anyhow::{Result, ensure};
pub(super) struct Installation {
    pub phase: InstallPhase,
    pub target: CallTarget,
    pub template_policy: TemplatePolicy,
    pub template_first: u32,
    pub template_count: u16,
    pub prototype_start: u16,
    pub prototype_count: u16,
    pub count: u16,
}
pub(super) fn prepare(
    owner: &str,
    namespace: bool,
    callback: u16,
    parent: Option<&Interface>,
    rows: &[Member],
    template_rows: &mut Vec<u16>,
) -> Result<Installation> {
    let phase = match owner {
        "Window" | "WindowProperties" | "EventTarget" => InstallPhase::Context,
        "Location" => InstallPhase::Location,
        _ if namespace => InstallPhase::Namespace,
        _ => InstallPhase::Constructor,
    };

    let count = u16::try_from(rows.len())?;
    let template_first = template_rows.len();
    let target = match phase {
        InstallPhase::Namespace | InstallPhase::Context => CallTarget::Absent,
        _ if callback == super::capability::UNSUPPORTED => CallTarget::Policy,
        _ => CallTarget::Native,
    };
    // Parents precede children. A template retains its entire parent chain,
    // including any Realm-specific native callback data.
    let mut reusable = target == CallTarget::Policy
        && (parent.is_none_or(|p| p.template_policy == TemplatePolicy::Session));
    let mut prototype_start = None;
    let mut prototype_count = 0;
    for (index, row) in rows.iter().enumerate() {
        let index = index as u16;
        if matches!(row.destination, Destination::Prototype | Destination::Both) {
            let start = *prototype_start.get_or_insert(index);
            ensure!(
                start + prototype_count == index,
                "non-contiguous prototype {owner}"
            );
            prototype_count += 1;
        }
        if matches!(
            row.destination,
            Destination::Interface | Destination::Instance | Destination::Both
        ) {
            template_rows.push(index);
            reusable &= row.target != CallTarget::Native && row.set_target != CallTarget::Native;
        }
    }
    Ok(Installation {
        count,
        phase,
        target,
        template_policy: if reusable {
            TemplatePolicy::Session
        } else {
            TemplatePolicy::Realm
        },
        template_first: template_first.try_into()?,
        template_count: (template_rows.len() - template_first).try_into()?,
        prototype_start: prototype_start.unwrap_or(0),
        prototype_count,
    })
}
pub(super) fn defer_leaves(
    interfaces: &mut [Interface],
    members: &[Member],
    objects: &[u16],
    anchors: &[u16],
) {
    // A native wrapper or a derived interface may need its prototype even if
    // the script never reads (or deletes) the corresponding global.
    let mut eager = vec![false; interfaces.len()];
    for &id in anchors.iter().chain(objects) {
        eager[usize::from(id)] = true;
    }
    for row in interfaces.iter() {
        if row.parent >= 0 {
            eager[row.parent as usize] = true;
        }
    }
    for (row, required) in interfaces.iter_mut().zip(eager) {
        if required || row.receiver != Receiver::Signature || row.phase != InstallPhase::Constructor
        {
            continue;
        }
        // Native templates capture callbacks eagerly. Deferred prototype rows
        // must not require a session or read mutable JS intrinsics later.
        let start = row.first as usize + usize::from(row.prototype_start);
        let prototype = &members[start..start + usize::from(row.prototype_count)];
        if !prototype.iter().any(|m| {
            matches!(
                m.target,
                CallTarget::Native | CallTarget::ArrayIntrinsic | CallTarget::Alias
            ) || m.set_target == CallTarget::Native
        }) {
            row.phase = InstallPhase::DeferredConstructor;
            // Only leaves reach this point. Deferring a constructor alone
            // still permits an eager template with static/instance members.
            if row.target == CallTarget::Policy && row.template_count == 0 {
                row.template_policy = TemplatePolicy::Deferred;
            }
        }
    }
}
