//! Realm installation and navigation transactions. V8 calls may synchronously
//! retire other Realms, so no reference into State crosses the adapter boundary.
use super::{
    Runtime, State,
    web::{Effect, WebHost},
};
use crate::{
    error::ErrorCode,
    navigation::{Command, Decision, Plan},
    scheduler::timers::TimerOp,
};

type Result<T> = std::result::Result<T, i32>;
fn check(status: i32) -> Result<()> {
    if status == 0 { Ok(()) } else { Err(status) }
}
impl Runtime {
    pub(crate) fn window_state<T>(
        &self,
        f: impl FnOnce(&mut State) -> std::result::Result<T, ErrorCode>,
    ) -> Result<T> {
        let mut value = None;
        check(self.access(false, |state| match f(state) {
            Ok(v) => {
                value = Some(v);
                0
            }
            Err(e) => e as i32,
        }))?;
        value.ok_or(ErrorCode::Panic as i32)
    }
    fn mount(&self, host: &impl WebHost, plan: &Plan) -> Result<u64> {
        let realm = plan.realm;
        let (document, same) = self.window_state(|s| {
            if s.inbox().close_requested() {
                return Err(ErrorCode::Closed);
            }
            if s.dom_mut().active_document(realm).is_some() {
                return Err(ErrorCode::AlreadySettled);
            }
            s.timers.command(TimerOp::Register as u32, realm, 0)?;
            let doc = s.dom_mut().document(realm, true);
            Ok((doc, s.agents.same_origin(plan.parent, realm)))
        })?;
        check(host.install(plan, document, same))?;
        Ok(document)
    }
    pub(crate) fn install_root(&self, host: &impl WebHost, realm: u64) -> Result<()> {
        self.window_state(|s| {
            if realm == 0 || s.dom_mut().active_document(realm).is_some() {
                return Err(ErrorCode::AlreadySettled);
            }
            s.navigate(realm, Command::Root)
        })?;
        let plan = Plan {
            realm,
            top: realm,
            ..Default::default()
        };
        if let Err(e) = self.mount(host, &plan) {
            self.rollback_mount(host, realm);
            return Err(e);
        }
        Ok(())
    }
    fn record_cleanup(&self, status: i32) {
        if status != 0 {
            self.access(true, |state| {
                state.cleanup_failed(status);
                0
            });
        }
    }
    fn rollback_mount(&self, host: &impl WebHost, realm: u64) {
        // The adapter might fail before its one-shot cleanup hook was installed.
        self.record_cleanup(host.effect(Effect::Detach, realm));
        let cleanup = self.window_state(|s| {
            if s.dom_mut().active_document(realm).is_some() {
                if let Err(e) = s.timers.command(TimerOp::Retire as u32, realm, 0) {
                    s.cleanup_failed(e as i32);
                }
                s.dom_mut().close_realm(realm);
            }
            s.navigate(realm, Command::Detach)
        });
        if let Err(e) = cleanup {
            self.record_cleanup(e);
        }
    }
    pub(super) fn create_frame(&self, host: &impl WebHost, plan: &Plan) -> i32 {
        let child = match host.open_window(plan) {
            Ok(id) => id,
            Err(e) => return e,
        };
        let attached =
            self.window_state(|s| s.navigate(plan.parent, Command::Attach(plan.node, child)));
        let result = attached.and_then(|frame| self.mount(host, &frame));
        if let Err(error) = result {
            self.rollback_mount(host, child);
            self.record_cleanup(host.frame(&Plan {
                decision: Decision::RetireFrame,
                realm: child,
                node: plan.node,
                parent: plan.parent,
                ..Default::default()
            }));
            return error;
        }
        0
    }
    fn commit_window(&self, host: &impl WebHost, plan: Plan) -> Result<u64> {
        let realm = plan.realm;
        let sequence = plan.sequence;
        check(host.effect(Effect::DetachForReplace, realm))?;
        let next = host.open_window(&plan)?;
        let installed = self.window_state(|s| s.navigate(realm, Command::Replace(sequence, next)));
        let installed = match installed {
            Ok(p) => p,
            Err(e) => {
                if plan.parent != 0 {
                    let parent = plan.parent;
                    self.record_cleanup(host.frame(&Plan {
                        realm: next,
                        decision: Decision::RetireFrame,
                        ..plan
                    }));
                    if let Err(status) = self.window_state(|s| s.navigate(realm, Command::Detach)) {
                        self.record_cleanup(status);
                    }
                    self.record_cleanup(host.effect(Effect::PublishChildren, parent));
                } else {
                    self.record_cleanup(host.effect(Effect::Detach, next));
                }
                return Err(e);
            }
        };
        let document = match self.mount(host, &installed) {
            Ok(doc) => doc,
            Err(e) => {
                self.rollback_mount(host, next);
                if installed.parent != 0 {
                    self.record_cleanup(host.frame(&Plan {
                        decision: Decision::RetireFrame,
                        ..installed
                    }));
                    self.record_cleanup(host.effect(Effect::PublishChildren, installed.parent));
                }
                return Err(e);
            }
        };
        if installed.decision == Decision::Load {
            if installed.parent == 0 {
                self.window_state(|s| {
                    s.bind_navigation_document(sequence, next);
                    Ok(())
                })?;
            }
            check(self.start_document(host, next, document, plan.deadline))?;
        }
        Ok(next)
    }
    pub(crate) fn commit_web(
        &self,
        host: &impl WebHost,
        realm: u64,
        node: u64,
        sequence: u64,
    ) -> Result<u64> {
        let old = if node == 0 {
            realm
        } else {
            self.window_state(|s| Ok(s.frame_realm(node)))?
        };
        if old == 0 {
            return Ok(0);
        }
        let prepared = self.window_state(|s| s.navigate(old, Command::Commit(sequence)));
        if node != 0 && matches!(prepared, Err(e) if e == ErrorCode::StaleDocument as i32) {
            return Ok(0);
        }
        // DetachForReplace consumes the old Realm's one-shot cleanup hook. From
        // this point a failed top-level replacement cannot resume the old page.
        let replacing_root = node == 0 && prepared.is_ok();
        match prepared.and_then(|plan| self.commit_window(host, plan)) {
            Ok(next) => Ok(next),
            Err(e) => {
                if node == 0 {
                    if let Err(status) = self.window_state(|s| {
                        s.finish_navigation(sequence, e);
                        let _ = s.navigate(old, Command::Abort(sequence));
                        Ok(())
                    }) {
                        self.record_cleanup(status);
                    }
                    if replacing_root {
                        // Publish the original failure before cancelling sibling work.
                        if let Err(error) = self.inbox.request_close() {
                            self.record_cleanup(error as i32);
                        }
                    }
                } else if let Some(frame) =
                    self.window_state(|s| s.retire_failed_frame(node, old, sequence))?
                {
                    self.record_cleanup(host.frame(&frame));
                    if let Err(status) = self.window_state(|s| s.navigate(old, Command::Detach)) {
                        self.record_cleanup(status);
                    }
                    self.record_cleanup(host.effect(Effect::PublishChildren, frame.parent));
                }
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        loading::{Action, Fetch},
        runtime::{documents::DocumentHost, host_actions::Outcome},
    };
    struct Fail<'a>(&'a Runtime, bool);
    impl DocumentHost for Fail<'_> {
        fn execute(&self, _: u64, _: Action) -> Outcome {
            unreachable!()
        }
        fn fetch(&self, _: u64, _: u64, _: &Fetch) -> Result<u64> {
            unreachable!()
        }
        fn queue(&self, _: u64, _: u64) -> i32 {
            unreachable!()
        }
        fn cancel(&self, _: &[u64]) -> i32 {
            0
        }
    }
    impl WebHost for Fail<'_> {
        fn effect(&self, op: Effect, id: u64) -> i32 {
            match op {
                Effect::DetachForReplace => self.0.close_web(self, id, false),
                Effect::Detach => 71,
                _ => 0,
            }
        }
        fn frame(&self, _: &Plan) -> i32 {
            unreachable!()
        }
        fn open_window(&self, _: &Plan) -> Result<u64> {
            if self.1 { Ok(2) } else { Err(72) }
        }
        fn install(&self, plan: &Plan, _: u64, _: bool) -> i32 {
            if plan.realm == 2 { 73 } else { 0 }
        }
    }
    #[test]
    fn replacement_failure_seals_only_after_irreversible_detach() {
        for install in [false, true] {
            let rt = Runtime::new();
            let host = Fail(&rt, install);
            rt.install_root(&host, 1).unwrap();
            let plan = rt.window_state(|s| s.navigate(1, Command::Reset)).unwrap();
            assert!(rt.commit_web(&host, 1, 0, plan.sequence + 1).is_err());
            assert!(!rt.inbox.close_requested());
            assert_eq!(
                rt.commit_web(&host, 1, 0, plan.sequence),
                Err(if install { 73 } else { 72 })
            );
            assert!(rt.inbox.close_requested());
            assert_eq!(rt.cleanup_failures(), u64::from(install));
            rt.window_state(|s| {
                for id in [1, 2] {
                    assert!(s.dom_mut().active_document(id).is_none());
                }
                Ok(())
            })
            .unwrap();
        }
    }
}
