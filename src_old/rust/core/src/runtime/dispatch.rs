//! Owner selection and dispatch. All executor calls happen outside State locks.
use super::{Runtime, host_actions::ActiveTask};
use crate::error::ErrorCode;
use crate::scheduler::{self, operations};
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

impl Runtime {
    pub(crate) fn wake_generation(&self) -> Result<u64, ErrorCode> {
        self.inbox.generation()
    }

    fn close_requested_task(&self, failures_before: u64) -> Result<scheduler::TaskRun, ErrorCode> {
        let status = self.access(false, |state| {
            state.stop_requested_operations();
            0
        });
        if status != 0 {
            return Err(if status == ErrorCode::Closed as i32 {
                ErrorCode::Closed
            } else {
                ErrorCode::Panic
            });
        }
        if self.cleanup_failures() != failures_before {
            return Err(ErrorCode::ProviderFailure);
        }
        Ok(scheduler::TaskRun::CloseRequested)
    }

    /// One owner task; waiting and JS executor calls never hold the State lock.
    pub(crate) fn run_one(&self, timeout: Duration) -> Result<scheduler::TaskRun, ErrorCode> {
        self.run_one_with(timeout, None)
    }
    pub(crate) fn run_one_with(
        &self,
        timeout: Duration,
        executor: Option<&mut dyn FnMut(scheduler::EvaluationTask, u64) -> i32>,
    ) -> Result<scheduler::TaskRun, ErrorCode> {
        self.run_one_with_generation(timeout, None, executor)
    }
    pub(crate) fn run_one_with_generation(
        &self,
        timeout: Duration,
        generation: Option<u64>,
        mut executor: Option<&mut dyn FnMut(scheduler::EvaluationTask, u64) -> i32>,
    ) -> Result<scheduler::TaskRun, ErrorCode> {
        if !self.is_owner() {
            return Err(ErrorCode::WrongThread);
        }
        if self.provider_callback.get() {
            return Err(ErrorCode::InvalidArgument);
        }
        if self.pumping.replace(true) {
            return Err(ErrorCode::InvalidArgument);
        }
        struct Pump<'a>(&'a Cell<bool>);
        impl Drop for Pump<'_> {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        let _pump = Pump(&self.pumping);
        let failures_before = self.cleanup_failures();
        if self.inbox.close_requested() {
            return self.close_requested_task(failures_before);
        }
        let started = Instant::now();
        let mut until_deadline = None;
        let status = self.access(false, |state| {
            if state.expire_operations() != 0 {
                until_deadline = Some((Instant::now(), Duration::ZERO));
            }
            if let Some(deadline) = state.next_deadline() {
                let until = Duration::from_nanos(deadline.saturating_sub(state.operation_now_ns()));
                if until_deadline.is_none() {
                    until_deadline = Some((Instant::now(), until));
                }
            }
            0
        });
        if status != 0 {
            return Err(if status == ErrorCode::WrongThread as i32 {
                ErrorCode::WrongThread
            } else if status == ErrorCode::Closed as i32 {
                ErrorCode::Closed
            } else {
                ErrorCode::Panic
            });
        }
        let mut wait = timeout.saturating_sub(started.elapsed());
        if let Some((observed, until)) = until_deadline {
            let remaining = until.saturating_sub(observed.elapsed());
            if remaining <= wait {
                wait = remaining;
            }
        }
        // Expiration in the access above may itself have queued a delivery.
        if !self.ready_resources.borrow().is_empty() {
            wait = Duration::ZERO;
        }
        let message = match self.inbox.pop_if_unchanged(generation, wait) {
            Ok(message) => message,
            Err(ErrorCode::Closed) if self.inbox.close_requested() => {
                return self.close_requested_task(failures_before);
            }
            Err(error) => return Err(error),
        };
        // Owner setup runs after selection, outside both queue and state locks.
        // A prepared evaluation continues on this turn, without a second post.
        let message = match message {
            Some(scheduler::Delivery::Owner(command)) => {
                let mut deadline = Ok(command.deadline);
                if command.deadline != 0 {
                    let status = self.access(false, |s| {
                        if s.operation_now_ns() >= command.deadline {
                            deadline = Err(ErrorCode::TimedOut);
                        }
                        0
                    });
                    if status != 0 {
                        return Err(ErrorCode::Closed);
                    }
                }
                let task = (command.prepare)(self, deadline);
                if self.inbox.close_requested() {
                    return self.close_requested_task(failures_before);
                }
                let Some(task) = task else {
                    if self.cleanup_failures() != failures_before {
                        return Err(ErrorCode::ProviderFailure);
                    }
                    return Ok(scheduler::TaskRun::Executed);
                };
                Some(match task.kind {
                    scheduler::EvaluationKind::Script => scheduler::Delivery::Evaluate(task),
                    scheduler::EvaluationKind::Callback => scheduler::Delivery::Callback(task),
                })
            }
            other => other,
        };
        let executed = message.is_some();
        if let Some(scheduler::Delivery::Evaluate(task) | scheduler::Delivery::Callback(task)) =
            message
        {
            let mut selected = None;
            let status = self.access(false, |state| {
                if task.cancelled.load(std::sync::atomic::Ordering::Acquire) {
                    let _ = state.cancel_operation(task.operation);
                } else if let Ok(info) = state.operation_info(task.operation)
                    && info.state == operations::OperationState::Pending as u32
                {
                    selected = Some(info);
                }
                0
            });
            if status != 0 {
                return Err(ErrorCode::Panic);
            }
            if let Some(info) = selected {
                let operation = task.operation;
                scheduler::trace_evaluation(
                    operation,
                    match task.kind {
                        scheduler::EvaluationKind::Script => "owner_delivered",
                        scheduler::EvaluationKind::Callback => "callback_delivered",
                    },
                );
                let status = match executor.as_mut() {
                    Some(executor) => {
                        self.active_task.set(Some(ActiveTask::new(&task, info)));
                        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            executor(task, info.deadline_ns)
                        }));
                        self.active_task.take();
                        result.unwrap_or(ErrorCode::Panic as i32)
                    }
                    None => ErrorCode::NotSupported as i32,
                };
                if self.inbox.close_requested() {
                    return self.close_requested_task(failures_before);
                }
                // The executor must finish the same ticket; never leave a waiter
                // Pending if it fails or returns without settling the operation.
                self.access(false, |state| {
                    if state
                        .operation_info(operation)
                        .is_ok_and(|i| i.state == operations::OperationState::Pending as u32)
                    {
                        let error = if status == 0 {
                            ErrorCode::Panic as i32
                        } else {
                            status
                        };
                        let _ = state.finish_operation(operation, error, Vec::new());
                    }
                    0
                });
            }
            if self.cleanup_failures() != failures_before {
                return Err(ErrorCode::ProviderFailure);
            }
            return Ok(scheduler::TaskRun::Executed);
        }
        if let Some(scheduler::Delivery::Socket(operation, active, event)) = message {
            let mut listener = Ok(None);
            let status = self.access(false, |state| {
                listener = state.socket_listener(operation, event.kind);
                0
            });
            if status != 0 {
                return Err(ErrorCode::Panic);
            }
            // access() also settles deadlines. A retired waiter may already have
            // released the borrowed callback context by the time we leave the lock.
            if active.load(std::sync::atomic::Ordering::Acquire)
                && !self.inbox.close_requested()
                && let Some(notify) = listener?
            {
                self.provider_call(|| {
                    notify(operation, event.kind, &event.data);
                    Ok(())
                })
                .map_err(|_| ErrorCode::Panic)?;
            }
            if self.cleanup_failures() != failures_before {
                return Err(ErrorCode::ProviderFailure);
            }
            return Ok(scheduler::TaskRun::Executed);
        }
        let mut result = Ok(());
        let status = self.access(false, |state| {
            result = match message {
                Some(scheduler::Delivery::Finish {
                    operation,
                    error,
                    data,
                }) => state.finish_operation(operation, error, data),
                Some(scheduler::Delivery::Cancel(operation)) => state.cancel_operation(operation),
                Some(
                    scheduler::Delivery::Owner(_)
                    | scheduler::Delivery::Evaluate(_)
                    | scheduler::Delivery::Callback(_)
                    | scheduler::Delivery::Socket(..),
                ) => {
                    unreachable!()
                }
                None => {
                    state.expire_operations();
                    Ok(())
                }
            };
            0
        });
        if status != 0 {
            return Err(ErrorCode::Panic);
        }
        result?;
        if self.cleanup_failures() != failures_before {
            return Err(ErrorCode::ProviderFailure);
        }
        Ok(if executed {
            scheduler::TaskRun::Executed
        } else if until_deadline.is_some_and(|(observed, until)| observed.elapsed() >= until) {
            scheduler::TaskRun::Deadline
        } else {
            scheduler::TaskRun::Idle
        })
    }
}
