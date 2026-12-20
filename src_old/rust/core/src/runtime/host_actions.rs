//! Synchronous engine actions inside an existing owner task. No V8 or C ABI types.
use super::{Runtime, State};
use crate::error::ErrorCode;
use crate::scheduler::{
    EvaluationTask,
    operations::{OperationInfo, OperationState},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub(crate) struct ActiveTask {
    info: OperationInfo,
    realm: u64,
    cancelled: Arc<AtomicBool>,
}

impl ActiveTask {
    pub(super) fn new(task: &EvaluationTask, info: OperationInfo) -> Self {
        Self {
            info,
            realm: task.realm,
            cancelled: task.cancelled.clone(),
        }
    }
}

use crate::loading::{Action, Step};
#[derive(Clone, Copy)]
pub(crate) enum Outcome {
    Completed,
    Exception,
    Terminated,
    HostFailure,
}

impl Runtime {
    fn with_current_task<T>(
        &self,
        task: &ActiveTask,
        read: impl FnOnce(&mut State) -> Result<T, ErrorCode>,
    ) -> Result<T, ErrorCode> {
        if self.inbox.close_requested() || task.cancelled.load(Ordering::Acquire) {
            return Err(ErrorCode::Closed);
        }
        let mut result = Err(ErrorCode::Panic);
        let status = self.access(false, |state| {
            result = (|| {
                let info = task.info;
                state.lifecycle().validate(info.document)?;
                if state.lifecycle().info(info.document.document)?.realm != task.realm {
                    return Err(ErrorCode::StaleDocument);
                }
                if info.deadline_ns != 0 && state.operation_now_ns() >= info.deadline_ns {
                    return Err(ErrorCode::TimedOut);
                }
                if state.operation_info(info.operation)?.state != OperationState::Pending as u32 {
                    return Err(ErrorCode::AlreadySettled);
                }
                read(state)
            })();
            0
        });
        match status {
            0 => result,
            x if x == ErrorCode::Closed as i32 => Err(ErrorCode::Closed),
            _ => Err(ErrorCode::Panic),
        }
    }

    // Inline insertion can reenter this path while the enclosing task is
    // already claimed. Never borrow the DOM across an engine call.
    pub(crate) fn execute_action(
        &self,
        action: Action,
        mut execute: impl FnMut(Action) -> Outcome,
    ) -> Outcome {
        let Action::ExecuteClassic { node, .. } = action else {
            return execute(action);
        };
        if self.access(false, |s| {
            i32::from(s.dom_mut().push_current_script(node).is_err())
        }) != 0
        {
            return Outcome::HostFailure;
        }
        let result = execute(action);
        if self.access(false, |s| {
            s.dom_mut().pop_current_script();
            0
        }) != 0
        {
            return Outcome::HostFailure;
        }
        result
    }
    // Recheck each candidate after the previous script: JS may synchronously
    // remove siblings, adopt them or close the entire browsing context.
    pub(crate) fn prepare_scripts(
        &self,
        nodes: &[u64],
        mut start: impl FnMut(u64, u64, Option<crate::loading::Fetch>) -> i32,
        mut execute: impl FnMut(u64, Action) -> Outcome,
    ) -> i32 {
        use crate::loading::Preparation;
        for &node in nodes {
            let mut prepared = None;
            let status = self.access(false, |state| match state.prepare_script(node) {
                Ok(value) => {
                    prepared = value;
                    0
                }
                Err(e) => e as i32,
            });
            if status != 0 {
                return status;
            }
            let Some((realm, work)) = prepared else {
                continue;
            };
            let status = match work {
                Preparation::Inline(action) => {
                    match self.execute_action(action, |a| execute(realm, a)) {
                        Outcome::Completed | Outcome::Exception => 0,
                        Outcome::Terminated => ErrorCode::Closed as i32,
                        Outcome::HostFailure => ErrorCode::Panic as i32,
                    }
                }
                Preparation::External(fetch, deadline) => start(realm, deadline, fetch),
            };
            if status != 0 {
                return status;
            }
        }
        0
    }

    // Claim once per selected task. Reentrant DOM operations are legal, but cannot
    // consume this same task again. The outer scheduler alone settles its ticket.
    pub(crate) fn run_document(
        &self,
        realm: u64,
        mut execute: impl FnMut(Action) -> Outcome,
    ) -> Result<bool, ErrorCode> {
        if !self.is_owner() {
            return Err(ErrorCode::WrongThread);
        }
        let task = self.active_task.take().ok_or(ErrorCode::InvalidArgument)?;
        if task.realm != realm {
            return Err(ErrorCode::StaleDocument);
        }
        let step = self.with_current_task(&task, |state| {
            let (dom, documents) = state.document_parts();
            documents.step(dom, realm)
        })?;
        let finished = matches!(step, Step::Finish(_));
        let actions = match step {
            Step::Wait => return Ok(false),
            Step::Run(a) | Step::Finish(a) => a,
        };
        for action in actions {
            let result = self.execute_action(action, &mut execute);
            self.with_current_task(&task, |state| {
                state.active_load(realm)?;
                Ok(())
            })?;
            match result {
                Outcome::Completed | Outcome::Exception => {}
                Outcome::Terminated | Outcome::HostFailure => return Err(ErrorCode::Panic),
            }
        }
        Ok(finished)
    }
}
