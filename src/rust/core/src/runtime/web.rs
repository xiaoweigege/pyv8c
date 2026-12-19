//! Session-wide sequencing. No State borrow spans an engine or transport call.
use super::{
    Runtime,
    documents::{DocumentHost, Turn},
};
use crate::{
    dom::command::{DomOperation, Effects, Output},
    navigation::{Command, Decision, FrameUpdate, Plan},
};

#[repr(u32)]
#[derive(Clone, Copy)]
pub(crate) enum Effect {
    Fetches = 1,
    ReleaseObserver,
    Timers,
    Events,
    Resources,
    InvalidateCallbacks,
    Nodes,
    ClearRealms,
    Templates,
    ClearChildren,
    ClearSessionSlots,
    PublishChildren,
    QueueObserver,
    DetachForReplace,
    Detach,
    ReleaseEvents,
}
pub(crate) trait WebHost: DocumentHost {
    fn effect(&self, effect: Effect, realm: u64) -> i32;
    fn frame(&self, plan: &Plan) -> i32;
    fn open_window(&self, plan: &Plan) -> Result<u64, i32>;
    fn install(&self, plan: &Plan, document: u64, same_origin: bool) -> i32;
}

// Keep the first failure, but always run the remaining cleanup actions.
#[derive(Default)]
struct Cleanup(i32);
impl Cleanup {
    fn record(&mut self, status: i32) {
        if self.0 == 0 {
            self.0 = status;
        }
    }
}
impl Runtime {
    pub(crate) fn close_web(&self, host: &impl WebHost, realm: u64, detach: bool) -> i32 {
        use Effect::*;
        let mut error = Cleanup::default();
        if realm == 0 {
            // Detach only contexts belonging to this adapter. Each cleanup reenters
            // this method with its own Realm and retires descendants first.
            for op in [
                ClearRealms,
                Fetches,
                Resources,
                InvalidateCallbacks,
                Nodes,
                Events,
                Timers,
                Templates,
            ] {
                error.record(host.effect(op, 0));
            }
            return error.0;
        }
        {
            error.record(host.effect(Fetches, realm));
            let mut retired = Vec::new();
            error.record(self.access(false, |state| {
                retired = state.dom_mut().retire_observers(realm);
                state
                    .timers
                    .command(crate::scheduler::timers::TimerOp::Retire as u32, realm, 0)
                    .map_or_else(|e| e as i32, |_| 0)
            }));
            for id in retired {
                error.record(host.effect(ReleaseObserver, id));
            }
            error.record(host.effect(Timers, realm));
        }
        error.record(self.drive_document(host, realm, Turn::Retire));
        let mut children = Vec::new();
        error.record(self.access(false, |state| {
            let plans = state.close_children(realm);
            match plans {
                Ok(actions) => {
                    children = actions;
                    0
                }
                Err(e) => e as i32,
            }
        }));
        let had_children = !children.is_empty();
        for child in children {
            error.record(host.frame(&child));
        }
        {
            if had_children {
                error.record(host.effect(ClearChildren, realm));
            }
            if detach {
                error.record(self.access(false, |s| {
                    s.navigate(realm, Command::Detach)
                        .map_or_else(|e| e as i32, |_| 0)
                }));
            }
            error.record(host.effect(ClearSessionSlots, realm));
            error.record(self.access(false, |s| {
                #[cfg(feature = "test-probes")]
                {
                    *s.probes_mut().realm_closes.entry(realm).or_default() += 1;
                }
                s.dom_mut().close_realm(realm);
                0
            }));
            error.record(host.effect(Events, realm));
        }
        error.0
    }

    pub(crate) fn web_dom(
        &self,
        host: Option<&impl WebHost>,
        cmd: crate::dom::command::Command<'_>,
    ) -> Result<Output, i32> {
        use DomOperation::*;
        let op = cmd.op;
        let mutation = matches!(
            op,
            AppendChild
                | RemoveChild
                | DetachNode
                | AdoptNode
                | SetScriptText
                | SetAttribute
                | RemoveAttribute
                | SetScriptAsync
        );
        self.dom_transaction(host, mutation, |state| {
            let mut output = state.run_dom(cmd)?;
            let effects = std::mem::take(&mut output.effects);
            Ok((output, effects))
        })
    }
    pub(crate) fn dispatch_web(
        &self,
        host: Option<&impl WebHost>,
        target: u64,
        op: crate::WebOperation<'_>,
    ) -> Result<pyv8c_idl::WebResult, i32> {
        let expected = op.result_type();
        self.dom_transaction(host, op.mutates_dom(), |state| {
            let mut effects = Effects::default();
            let value = state.dom_mut().web_api(target, op, &mut effects)?;
            if !value.matches(expected) {
                return Err(crate::error::ErrorCode::InvalidArgument as i32);
            }
            Ok((value, effects))
        })
    }
    fn dom_transaction<T>(
        &self,
        host: Option<&impl WebHost>,
        mutation: bool,
        execute: impl FnOnce(&mut super::State) -> Result<(T, Effects), i32>,
    ) -> Result<T, i32> {
        if mutation && host.is_none() {
            return Err(crate::error::ErrorCode::InvalidArgument as i32);
        }
        let mut queued = Vec::new();
        let mut result_slot = None;
        let status = self.access(false, |state| {
            let result = execute(state);
            match result {
                Ok(reply) => {
                    if mutation {
                        queued = state.dom_mut().schedule_observers();
                    }
                    result_slot = Some(reply);
                    0
                }
                Err(e) => e,
            }
        });
        if status != 0 {
            return Err(status);
        }
        let (value, effects) = result_slot.ok_or(crate::error::ErrorCode::Panic as i32)?;
        if mutation && let Some(host) = host {
            let status = self.apply_mutation(host, effects, &queued);
            if status != 0 {
                return Err(status);
            }
        }
        Ok(value)
    }
    fn apply_mutation(&self, host: &impl WebHost, effects: Effects, queued: &[u64]) -> i32 {
        for pair in queued.chunks_exact(2) {
            if host.effect(Effect::QueueObserver, pair[0]) != 0 {
                let status = self.access(false, |s| {
                    s.dom_mut().retry_observers(pair[1]);
                    0
                });
                if status != 0 {
                    return status;
                }
            }
        }
        if let Some((realm, frames)) = effects.frames {
            let status = self.update_frames(host, realm, &frames);
            if status != 0 {
                return status;
            }
        }
        if !effects.scripts.is_empty() {
            let status = self.prepare_scripts(
                &effects.scripts,
                |realm, deadline, fetch| {
                    fetch.map_or(0, |f| self.start_fetch(host, realm, deadline, f))
                },
                |realm, action| host.execute(realm, action),
            );
            if status != 0 {
                return status;
            }
        }
        if let Some((frame, name)) = effects.attribute_frame {
            return self.start_frame(host, frame, None, Some(&name));
        }
        0
    }
    pub(crate) fn update_frames(&self, host: &impl WebHost, parent: u64, nodes: &[u64]) -> i32 {
        let mut updates = Vec::new();
        let status = self.access(false, |s| match s.reconcile_frames(parent, nodes) {
            Ok(batch) => {
                updates = batch;
                0
            }
            Err(e) => e as i32,
        });
        if status != 0 {
            return status;
        }
        // Snapshot identities after attachment, before the first load listener can move a sibling.
        let mut starts = Vec::new();
        for update in updates {
            let status = match update {
                FrameUpdate::Retire(p) => host.frame(&p),
                FrameUpdate::Create(p) => self.create_frame(host, &p),
                FrameUpdate::Publish(id) => host.effect(Effect::PublishChildren, id),
                FrameUpdate::Start(node) => {
                    starts.push((node, 0));
                    0
                }
            };
            if status != 0 {
                return status;
            }
        }
        if starts.is_empty() {
            return 0;
        }
        let status = self.access(false, |s| {
            for (node, realm) in &mut starts {
                *realm = s.frame_realm(*node);
            }
            0
        });
        if status != 0 {
            return status;
        }
        for (node, realm) in starts {
            let status = self.start_frame(host, node, Some(realm), None);
            if status != 0 {
                return status;
            }
        }
        0
    }
    fn start_frame(
        &self,
        host: &impl WebHost,
        node: u64,
        expected: Option<u64>,
        attr: Option<&str>,
    ) -> i32 {
        let mut plan = Plan::default();
        let status = self.access(false, |s| {
            let realm = s.frame_realm(node);
            if realm == 0 || expected.is_some_and(|id| id != realm) || s.inbox().close_requested() {
                return 0;
            }
            match s.navigate(0, Command::Frame(node, attr)) {
                Ok(p) => {
                    plan = p;
                    0
                }
                Err(e) => e as i32,
            }
        });
        if status != 0 || plan.decision == Decision::Ignore {
            return status;
        }
        if plan.cancel != 0 {
            let status = host.cancel(&[plan.cancel]);
            if status != 0 {
                return status;
            }
        }
        host.frame(&plan)
    }
}
