use super::*;
use crate::{
    abi::{lifecycle::*, operations::*, runtime::*, scheduler::*},
    runtime::lifecycle::{DocumentToken, Handle},
    scheduler::operations::{CancelReason, OperationState, OperationStats},
};
use std::{
    mem::{align_of, offset_of, size_of},
    thread,
};
struct Fixture {
    runtime: *mut Runtime,
    token: DocumentToken,
    handles: Vec<EvaluationHandles>,
}
impl Fixture {
    fn new() -> Self {
        unsafe {
            let runtime = pyv8c_runtime_create();
            let mut browser = Handle::default();
            let mut profile = Handle::default();
            let mut page = Handle::default();
            let mut token = DocumentToken::default();
            assert_eq!(pyv8c_browser_create(runtime, &mut browser), 0);
            assert_eq!(pyv8c_profile_create(runtime, browser, &mut profile), 0);
            assert_eq!(pyv8c_page_create(runtime, profile, &mut page), 0);
            assert_eq!(pyv8c_page_document(runtime, page, &mut token), 0);
            assert_eq!(pyv8c_document_bind_realm(runtime, token, 1), 0);
            Self {
                runtime,
                token,
                handles: vec![],
            }
        }
    }
    fn prepare(&mut self) -> usize {
        unsafe {
            let options = OperationOptions {
                target: self.token.page,
                document: self.token,
                deadline_ns: 0,
                label: std::ptr::null(),
                label_len: 0,
                kind: 1,
                flags: 1,
            };
            let mut handles = EvaluationHandles {
                operation: OperationHandle::default(),
                command: std::ptr::null_mut(),
                waiter: std::ptr::null_mut(),
            };
            assert_eq!(
                pyv8c_evaluation_prepare(self.runtime, &options, 1, &mut handles),
                0
            );
            self.handles.push(handles);
            self.handles.len() - 1
        }
    }
    fn post(&self, id: usize) {
        unsafe {
            assert_eq!(
                pyv8c_evaluation_post(self.handles[id].command, b"script".as_ptr(), 6),
                0
            );
        }
    }
    fn take(&self, id: usize) -> OperationReply {
        unsafe {
            let mut reply = OperationReply::default();
            assert_eq!(pyv8c_waiter_take(self.handles[id].waiter, 0, &mut reply), 0);
            reply
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        unsafe {
            if !self.runtime.is_null() {
                assert_eq!(pyv8c_runtime_destroy(self.runtime), 0);
            }
            for h in &self.handles {
                pyv8c_evaluation_destroy(h.command);
                pyv8c_waiter_destroy(h.waiter);
            }
        }
    }
}
#[test]
fn execution_layout_input_validation_and_single_post_are_stable() {
    unsafe {
        assert_eq!(pyv8c_execution_abi_version(), 8);
        assert_eq!(
            (
                size_of::<EvaluationHandles>(),
                align_of::<EvaluationHandles>()
            ),
            (32, 8)
        );
        assert_eq!(
            [
                offset_of!(EvaluationHandles, operation),
                offset_of!(EvaluationHandles, command),
                offset_of!(EvaluationHandles, waiter)
            ],
            [0, 16, 24]
        );
        assert_eq!(
            (size_of::<EvaluationView>(), align_of::<EvaluationView>()),
            (64, 8)
        );
        assert_eq!(
            [
                offset_of!(EvaluationView, operation),
                offset_of!(EvaluationView, realm),
                offset_of!(EvaluationView, deadline_ns),
                offset_of!(EvaluationView, source),
                offset_of!(EvaluationView, source_len),
                offset_of!(EvaluationView, control),
                offset_of!(EvaluationView, kind),
                offset_of!(EvaluationView, reserved)
            ],
            [0, 16, 24, 32, 40, 48, 56, 60]
        );
        let mut f = Fixture::new();
        let options = OperationOptions {
            target: f.token.page,
            document: f.token,
            deadline_ns: 0,
            label: std::ptr::null(),
            label_len: 0,
            kind: 1,
            flags: 1,
        };
        let mut untouched = EvaluationHandles {
            operation: OperationHandle::default(),
            command: std::ptr::null_mut(),
            waiter: std::ptr::null_mut(),
        };
        assert_eq!(
            pyv8c_evaluation_prepare(f.runtime, &options, 999, &mut untouched),
            1
        );
        assert!(untouched.command.is_null() && untouched.waiter.is_null());
        let id = f.prepare();
        let h = &f.handles[id];
        assert_eq!(pyv8c_evaluation_post(h.command, [255].as_ptr(), 1), 1);
        assert_eq!(pyv8c_evaluation_post(h.command, [b'x', 0].as_ptr(), 2), 1);
        assert_eq!(pyv8c_evaluation_post(h.command, std::ptr::null(), 1), 1);
        f.post(id);
        assert_eq!(pyv8c_evaluation_post(h.command, b"again".as_ptr(), 5), 13);
        let mut out = 99;
        assert_eq!(pyv8c_runtime_run_one(f.runtime, 0, &mut out), 0);
        let mut reply = f.take(id);
        assert_eq!(reply.info.state, OperationState::Failed as u32);
        assert_eq!(reply.info.error, 10);
        pyv8c_operation_reply_free(&mut reply);
    }
}
unsafe extern "C" fn execute(context: *mut c_void, task: *const EvaluationView) -> i32 {
    unsafe {
        let runtime = context as *mut Runtime;
        let task = &*task;
        assert_eq!(task.realm, 1);
        assert_eq!(
            std::slice::from_raw_parts(task.source, task.source_len),
            b"script"
        );
        let mut output = 99;
        assert_eq!(pyv8c_runtime_run_one(runtime, 0, &mut output), 1);
        assert_eq!(output, 99);
        assert_eq!(pyv8c_runtime_destroy(runtime), 1);
        pyv8c_operation_finish(runtime, task.operation, 0, b"result".as_ptr(), 6)
    }
}
#[test]
fn cross_thread_script_uses_original_ticket_and_executor_cannot_reenter_pump_or_destroy() {
    unsafe {
        let mut f = Fixture::new();
        let id = f.prepare();
        let command = f.handles[id].command as usize;
        thread::spawn(move || {
            assert_eq!(
                pyv8c_evaluation_post(command as *const EvaluationPort, b"script".as_ptr(), 6),
                0
            )
        })
        .join()
        .unwrap();
        let mut out = 99;
        assert_eq!(
            pyv8c_runtime_run_one_with_executor(
                f.runtime,
                0,
                0,
                Some(execute),
                f.runtime.cast(),
                &mut out
            ),
            0
        );
        assert_eq!(out, 1);
        let mut reply = f.take(id);
        assert_eq!(reply.info.operation, f.handles[id].operation);
        assert_eq!(
            std::slice::from_raw_parts(reply.data, reply.data_len),
            b"result"
        );
        pyv8c_operation_reply_free(&mut reply);
        let mut stats = OperationStats::default();
        assert_eq!(pyv8c_operation_stats(f.runtime, &mut stats), 0);
        assert_eq!(
            (
                stats.submitted,
                stats.consumed,
                stats.pending,
                stats.terminal
            ),
            (1, 1, 0, 0)
        );
    }
}
unsafe extern "C" fn forgotten(_: *mut c_void, _: *const EvaluationView) -> i32 {
    0
}
#[test]
fn missing_executor_settlement_cannot_strand_waiters() {
    unsafe {
        let mut f = Fixture::new();
        let id = f.prepare();
        f.post(id);
        let mut out = 0;
        assert_eq!(
            pyv8c_runtime_run_one_with_executor(
                f.runtime,
                0,
                0,
                Some(forgotten),
                std::ptr::null_mut(),
                &mut out
            ),
            0
        );
        let mut reply = f.take(id);
        assert_eq!(reply.info.error, 255);
        pyv8c_operation_reply_free(&mut reply);
    }
}
#[test]
fn queued_cancel_navigation_and_close_remove_scripts_without_execution() {
    unsafe {
        for _ in 0..5 {
            let mut f = Fixture::new();
            let id = f.prepare();
            f.post(id);
            assert_eq!(pyv8c_evaluation_cancel(f.handles[id].command), 0);
            let mut out = 0;
            assert_eq!(
                pyv8c_runtime_run_one_with_executor(
                    f.runtime,
                    0,
                    0,
                    Some(execute),
                    f.runtime.cast(),
                    &mut out
                ),
                0
            );
            let mut reply = f.take(id);
            assert_eq!(reply.info.reason, CancelReason::Explicit as u32);
            pyv8c_operation_reply_free(&mut reply);
            let id = f.prepare();
            f.post(id);
            let mut next = DocumentToken::default();
            assert_eq!(
                pyv8c_page_replace_document(f.runtime, f.token, &mut next),
                0
            );
            let mut reply = f.take(id);
            assert_eq!(reply.info.reason, CancelReason::DocumentReplaced as u32);
            pyv8c_operation_reply_free(&mut reply);
            f.token = next;
            assert_eq!(pyv8c_document_bind_realm(f.runtime, next, 1), 0);
            let id = f.prepare();
            assert_eq!(pyv8c_runtime_destroy(f.runtime), 0);
            f.runtime = std::ptr::null_mut();
            assert_eq!(
                pyv8c_evaluation_post(f.handles[id].command, b"script".as_ptr(), 6),
                4
            );
            let mut reply = f.take(id);
            assert_eq!(reply.info.reason, CancelReason::RuntimeClosed as u32);
            pyv8c_operation_reply_free(&mut reply);
        }
    }
}

#[test]
fn independent_close_control_stops_acceptance_and_survives_runtime_destroy() {
    unsafe {
        let mut f = Fixture::new();
        let id = f.prepare();
        f.post(id);
        let mut control = std::ptr::null_mut();
        assert_eq!(pyv8c_execution_control_create(f.runtime, &mut control), 0);
        assert_eq!(pyv8c_execution_control_reason(control), 0);
        assert_eq!(pyv8c_execution_acknowledge_close(f.runtime), 1);
        let address = control as usize;
        thread::spawn(move || {
            assert_eq!(
                pyv8c_execution_request_close(address as *const ExecutionControl),
                0
            );
            assert_eq!(
                pyv8c_execution_request_close(address as *const ExecutionControl),
                0
            );
        })
        .join()
        .unwrap();
        assert_eq!(pyv8c_execution_control_reason(control), 2);
        let mut out = 99;
        assert_eq!(
            pyv8c_runtime_run_one_with_executor(
                f.runtime,
                0,
                1_000_000_000,
                Some(execute),
                f.runtime.cast(),
                &mut out
            ),
            0
        );
        assert_eq!(out, 3);
        let mut reply = f.take(id);
        assert_eq!(reply.info.reason, CancelReason::RuntimeClosed as u32);
        pyv8c_operation_reply_free(&mut reply);
        let options = OperationOptions {
            target: f.token.page,
            document: f.token,
            deadline_ns: 0,
            label: std::ptr::null(),
            label_len: 0,
            kind: 1,
            flags: 1,
        };
        let mut op = OperationHandle::default();
        assert_eq!(pyv8c_operation_submit(f.runtime, &options, &mut op), 4);
        assert_eq!(pyv8c_runtime_close(f.runtime), 0);
        assert_eq!(pyv8c_runtime_run_one(f.runtime, 0, &mut out), 4);
        assert_eq!(pyv8c_runtime_destroy(f.runtime), 0);
        f.runtime = std::ptr::null_mut();
        assert_eq!(pyv8c_execution_request_close(control), 4);
        pyv8c_execution_control_destroy(control);
    }
}

#[test]
fn executor_observes_only_its_command_cancellation_signal() {
    let mut f = Fixture::new();
    let first = f.prepare();
    let second = f.prepare();
    f.post(first);
    f.post(second);
    let command = f.handles[first].command as usize;
    let mut calls = 0;
    let mut executor = |task: EvaluationTask, _deadline| {
        calls += 1;
        let control = ExecutionControl {
            inbox: task.inbox,
            cancelled: Some(task.cancelled),
        };
        assert_eq!(control.reason(), 0);
        unsafe {
            assert_eq!(
                pyv8c_evaluation_cancel(command as *const EvaluationPort),
                if calls == 1 { 0 } else { 13 }
            );
            if calls == 1 {
                assert_eq!(control.reason(), 1);
                pyv8c_operation_cancel(f.runtime, task.operation)
            } else {
                assert_eq!(control.reason(), 0);
                pyv8c_operation_finish(f.runtime, task.operation, 0, std::ptr::null(), 0)
            }
        }
    };
    assert_eq!(
        unsafe { &*f.runtime }
            .run_one_with(Duration::ZERO, Some(&mut executor))
            .unwrap() as u32,
        1
    );
    assert_eq!(
        unsafe { &*f.runtime }
            .run_one_with(Duration::ZERO, Some(&mut executor))
            .unwrap() as u32,
        1
    );
    assert_eq!(calls, 2);
    unsafe {
        let mut a = f.take(first);
        let mut b = f.take(second);
        assert_eq!(a.info.reason, CancelReason::Explicit as u32);
        assert_eq!(b.info.state, OperationState::Completed as u32);
        pyv8c_operation_reply_free(&mut a);
        pyv8c_operation_reply_free(&mut b);
    }
}

#[test]
fn classic_action_reenters_dom_but_cannot_resume_a_replaced_document() {
    use crate::{
        loading::{Action, Load},
        runtime::host_actions::Outcome,
    };
    let mut f = Fixture::new();
    let runtime = unsafe { &*f.runtime };
    let mut events = Vec::new();
    for replace in [false, true] {
        let mut node = 0;
        runtime.access(false, |state| {
            let dom = state.dom_mut();
            let doc = dom.document(1, true);
            let (mut load, requests) = Load::begin(
                dom,
                doc,
                String::new(),
                &mut "https://local/".into(),
                "<script src=a></script>",
                true,
                u64::MAX,
            )
            .unwrap();
            node = requests[0].node;
            load.receive(node, 200, b"a", b"throw 1").unwrap();
            load.take_turn(0).unwrap();
            state.document_parts().1.loads.insert(1, load);
            0
        });
        let id = f.prepare();
        f.post(id);
        let mut result = None;
        let mut executor = |task: EvaluationTask, _| {
            result = Some(runtime.run_document(1, |action| match action {
                Action::ExecuteClassic { .. } => {
                    events.push("run");
                    runtime.access(false, |state| {
                        assert!(state.dom_mut().connected(node));
                        if replace {
                            state.replace_document(f.token).unwrap();
                        }
                        0
                    });
                    Outcome::Exception
                }
                Action::Load(_) => {
                    events.push("load");
                    Outcome::Completed
                }
                _ => panic!("a JS exception is not a fetch failure"),
            }));
            if replace {
                0
            } else {
                unsafe { pyv8c_operation_finish(f.runtime, task.operation, 0, std::ptr::null(), 0) }
            }
        };
        runtime
            .run_one_with(Duration::ZERO, Some(&mut executor))
            .unwrap();
        assert_eq!(
            result,
            Some(if replace {
                Err(ErrorCode::StaleDocument)
            } else {
                Ok(false)
            })
        );
        let mut reply = f.take(id);
        assert_eq!(reply.info.operation, f.handles[id].operation);
        unsafe {
            pyv8c_operation_reply_free(&mut reply);
        }
    }
    assert_eq!(events, ["run", "load", "run"]);
}

#[test]
fn group_evaluation_claims_one_delivery_and_keeps_the_original_ticket() {
    let mut f = Fixture::new();
    let id = f.prepare();
    unsafe {
        let mut control = std::ptr::null_mut();
        assert_eq!(pyv8c_execution_control_create(f.runtime, &mut control), 0);
        let mut stats = crate::scheduler::SchedulerStats::default();
        let command = f.handles[id].command.expose_provenance();
        (*control)
            .inbox
            .submit(crate::scheduler::OwnerCommand {
                deadline: 1_000_000_000,
                prepare: Box::new(move |_, limit| {
                    limit.unwrap();
                    let port = &*std::ptr::with_exposed_provenance::<EvaluationPort>(command);
                    port.claim("script".into()).ok()
                }),
            })
            .unwrap();
        pyv8c_execution_control_destroy(control);
        assert_eq!(pyv8c_scheduler_stats(f.runtime, &mut stats), 0);
        assert_eq!((stats.posted, stats.queued), (1, 1));
        let mut run = 0;
        assert_eq!(
            pyv8c_runtime_run_one_with_executor(
                f.runtime,
                0,
                0,
                Some(execute),
                f.runtime.cast(),
                &mut run
            ),
            0
        );
        let mut reply = f.take(id);
        assert_eq!(reply.info.operation, f.handles[id].operation);
        assert_eq!(reply.info.error, 0);
        pyv8c_operation_reply_free(&mut reply);
        assert_eq!(pyv8c_scheduler_stats(f.runtime, &mut stats), 0);
        assert_eq!(
            (stats.posted, stats.delivered, stats.queued, stats.waiters),
            (1, 1, 0, 0)
        );
    }
}
