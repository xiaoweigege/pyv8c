//! Each group owns its thread. Rust chooses the
//! wait budget, task source and the order of per-turn engine actions.
use super::Runtime;
use crate::{
    error::ErrorCode,
    scheduler::{TaskRun, timers::TimerOp},
};

#[derive(Clone, Copy)]
#[repr(u32)]
pub(crate) enum Action {
    Collect,
    Navigation,
    DeliverResource,
    Timer,
    Document,
}
impl Runtime {
    pub(crate) fn drive(
        &self,
        mut execute: impl FnMut(crate::scheduler::EvaluationTask, u64) -> i32,
        mut apply: impl FnMut(Action, u64, u32) -> Result<(), i32>,
    ) -> Result<(), i32> {
        if !self.is_owner() {
            return Err(ErrorCode::WrongThread as i32);
        }
        if self.driving.replace(true) {
            return Err(ErrorCode::InvalidArgument as i32);
        }
        struct Reset<'a>(&'a std::cell::Cell<bool>);
        impl Drop for Reset<'_> {
            fn drop(&mut self) {
                self.0.set(false)
            }
        }
        let _reset = Reset(&self.driving);
        let timer = |op: TimerOp| self.window_state(|s| s.timers.command(op as u32, 0, 0));
        let mut last_document = 0;
        let mut backlog = false;
        loop {
            let generation = self.wake_generation().map_err(|e| e as i32)?;
            let wait = if backlog {
                0
            } else {
                timer(TimerOp::Wait)?.wait
            };
            let task = self
                .run_one_with_generation(
                    std::time::Duration::from_nanos(wait),
                    Some(generation),
                    Some(&mut execute),
                )
                .map_err(|e| e as i32)?;
            apply(Action::Collect, 0, 0)?;
            if task == TaskRun::CloseRequested {
                return Ok(());
            }
            if self.inbox.close_requested() {
                continue;
            }
            if self.window_state(|s| Ok(s.navigation_pending()))? {
                apply(Action::Navigation, 0, 0)?;
            }
            if self.inbox.close_requested() {
                continue;
            }
            // Release the borrow before delivery: JS can synchronously settle more work.
            let next = self.ready_resources.borrow_mut().pop_front();
            if let Some(key) = next {
                apply(Action::DeliverResource, key, 0)?;
            }
            if self.inbox.close_requested() {
                continue;
            }
            // At most one document per turn. Wrap by Realm id; only a real
            // backlog bypasses sleep. Waiting transports are not runnable.
            let (realm, more) = self.window_state(|s| {
                let now = s.operation_now_ns();
                let mut count = 0;
                let realm = s
                    .documents
                    .loads
                    .iter()
                    .filter_map(|(&id, load)| load.needs_turn(now).then_some(id))
                    .inspect(|_| count += 1)
                    .min_by_key(|&id| (id <= last_document, id));
                Ok((realm, count > 1))
            })?;
            backlog = more;
            if let Some(realm) = realm {
                last_document = realm;
                apply(Action::Document, realm, 0)?;
            }
            if self.inbox.close_requested() {
                continue;
            }
            let due = timer(TimerOp::Pop)?;
            if due.id != 0 {
                apply(Action::Timer, due.realm, due.id)?
            }
        }
    }
}
