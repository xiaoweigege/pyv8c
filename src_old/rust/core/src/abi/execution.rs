//! Execution ABI v8: typed script/callback tasks and an owner-only executor hook.
use super::{
    boundary,
    operations::{OperationOptions, bytes, submission},
    output,
    scheduler::WaiterHandle,
};
use crate::{
    Runtime,
    error::ErrorCode,
    scheduler::{
        EvaluationPort, EvaluationTask, ExecutionControl,
        operations::{OperationHandle, OperationKind},
    },
};
use std::{ffi::c_void, time::Duration};
pub const EXECUTION_ABI_VERSION: u32 = 8;
#[repr(C)]
pub struct EvaluationHandles {
    pub operation: OperationHandle,
    pub command: *mut EvaluationPort,
    pub waiter: *mut WaiterHandle,
}
#[repr(C)]
pub struct EvaluationView {
    pub operation: OperationHandle,
    pub realm: u64,
    pub deadline_ns: u64,
    pub source: *const u8,
    pub source_len: usize,
    pub control: *const c_void,
    pub kind: u32,
    pub reserved: u32,
}
pub type Executor = unsafe extern "C" fn(*mut c_void, *const EvaluationView) -> i32;
const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    assert!(size_of::<EvaluationHandles>() == 32 && align_of::<EvaluationHandles>() == 8);
    assert!(offset_of!(EvaluationHandles, operation) == 0);
    assert!(
        offset_of!(EvaluationHandles, command) == 16 && offset_of!(EvaluationHandles, waiter) == 24
    );
    assert!(size_of::<EvaluationView>() == 64 && align_of::<EvaluationView>() == 8);
    assert!(offset_of!(EvaluationView, operation) == 0 && offset_of!(EvaluationView, realm) == 16);
    assert!(
        offset_of!(EvaluationView, deadline_ns) == 24 && offset_of!(EvaluationView, source) == 32
    );
    assert!(
        offset_of!(EvaluationView, source_len) == 40 && offset_of!(EvaluationView, control) == 48
    );
    assert!(offset_of!(EvaluationView, kind) == 56 && offset_of!(EvaluationView, reserved) == 60);
};
#[unsafe(no_mangle)]
pub extern "C" fn pyv8c_execution_abi_version() -> u32 {
    EXECUTION_ABI_VERSION
}
#[unsafe(no_mangle)]
pub extern "C" fn pyv8c_interrupt_wait(epoch: u64, ns: u64) -> u64 {
    crate::scheduler::interrupt_wait(epoch, ns)
}
#[unsafe(no_mangle)]
pub extern "C" fn pyv8c_interrupt_wake() {
    crate::scheduler::interrupt_wake()
}
/// # Safety
/// Owner Runtime, valid borrowed options and empty writable output. Realm must
/// be bound to the provided current document. Deadline is fixed at preparation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_evaluation_prepare(
    runtime: *mut Runtime,
    options: *const OperationOptions,
    realm: u64,
    out: *mut EvaluationHandles,
) -> i32 {
    unsafe {
        output(runtime, out, false, |state| {
            let input = submission(options)?;
            let document = input.document.ok_or(ErrorCode::InvalidArgument)?;
            state.lifecycle().validate(document)?;
            if input.kind != OperationKind::Embedder
                || realm == 0
                || state.lifecycle().info(document.document)?.realm != realm
            {
                return Err(ErrorCode::InvalidArgument);
            }
            let operation = state.submit_operation(input)?;
            let (port, waiter) = state.watch_operation(operation)?;
            Ok(EvaluationHandles {
                operation,
                command: Box::into_raw(Box::new(EvaluationPort::new(port, realm))),
                waiter: Box::into_raw(Box::new(WaiterHandle(waiter))),
            })
        })
    }
}
/// # Safety
/// Same ownership and Realm contract as evaluation_prepare. Creates an owner
/// task whose payload is a registered V8 callback, never a source string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_callback_prepare(
    runtime: *mut Runtime,
    options: *const OperationOptions,
    realm: u64,
    out: *mut EvaluationHandles,
) -> i32 {
    unsafe { pyv8c_evaluation_prepare(runtime, options, realm, out) }
}
/// # Safety
/// Live command, valid borrowed source bytes; no overlapping destruction.
/// Thread safe. Each command accepts at most one UTF-8 script.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_evaluation_post(
    command: *const EvaluationPort,
    source: *const u8,
    length: usize,
) -> i32 {
    boundary(|| {
        let Some(command) = (unsafe { command.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        let text = unsafe { bytes(source, length) }.and_then(|b| {
            std::str::from_utf8(b)
                .map(str::to_owned)
                .map_err(|_| ErrorCode::InvalidArgument)
        });
        let text = match text {
            Ok(text) if !text.contains('\0') => text,
            _ => return ErrorCode::InvalidArgument as i32,
        };
        command.post(text).map_or_else(|e| e as i32, |_| 0)
    })
}
/// # Safety
/// Live callback command, no overlapping destruction. Posts a CallbackTask
/// carrying no script source; execution uses its registered operation identity.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_callback_post(command: *const EvaluationPort) -> i32 {
    boundary(|| {
        let Some(command) = (unsafe { command.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        command.post_callback().map_or_else(|e| e as i32, |_| 0)
    })
}
/// # Safety
/// Live command, no overlapping destruction. Requests queued/active cancellation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_evaluation_cancel(command: *const EvaluationPort) -> i32 {
    boundary(|| {
        let Some(command) = (unsafe { command.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        command.cancel().map_or_else(|e| e as i32, |_| 0)
    })
}
/// # Safety
/// Unique command ownership, no calls may overlap destruction. Null is allowed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_evaluation_destroy(command: *mut EvaluationPort) {
    if !command.is_null() {
        unsafe {
            drop(Box::from_raw(command));
        }
    }
}
/// # Safety
/// Owner Runtime, writable output and callback/context valid for this call.
/// Callback is invoked outside locks, must not unwind, and must settle its ticket.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_runtime_run_one_with_executor(
    runtime: *mut Runtime,
    generation: u64,
    timeout_ns: u64,
    executor: Option<Executor>,
    context: *mut c_void,
    out: *mut u32,
) -> i32 {
    boundary(|| {
        let Some(runtime) = (unsafe { runtime.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        if out.is_null() {
            return ErrorCode::InvalidArgument as i32;
        }
        let mut execute = |task, deadline| invoke_executor(executor, context, task, deadline);
        match runtime.run_one_with_generation(
            Duration::from_nanos(timeout_ns),
            Some(generation),
            Some(&mut execute),
        ) {
            Ok(result) => {
                unsafe {
                    out.write(result as u32);
                }
                0
            }
            Err(e) => e as i32,
        }
    })
}

#[cfg(test)]
mod tests;

pub(super) fn invoke_executor(
    executor: Option<Executor>,
    context: *mut c_void,
    task: EvaluationTask,
    deadline: u64,
) -> i32 {
    let control = ExecutionControl {
        inbox: task.inbox.clone(),
        cancelled: Some(task.cancelled.clone()),
    };
    let view = EvaluationView {
        operation: task.operation,
        realm: task.realm,
        deadline_ns: deadline,
        source: task.source.as_ptr(),
        source_len: task.source.len(),
        control: std::ptr::from_ref(&control).cast(),
        kind: task.kind as u32,
        reserved: 0,
    };
    match executor {
        Some(callback) => unsafe { callback(context, &view) },
        None => ErrorCode::NotSupported as i32,
    }
}
/// # Safety
/// Owner Runtime and writable empty output; returned control is independently owned.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_execution_control_create(
    runtime: *mut Runtime,
    out: *mut *mut ExecutionControl,
) -> i32 {
    unsafe {
        output(runtime, out, false, |state| {
            Ok(Box::into_raw(Box::new(ExecutionControl {
                inbox: state.inbox(),
                cancelled: None,
            })))
        })
    }
}
/// # Safety
/// Live control borrowed for the call, without overlapping destruction. Thread safe.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_execution_control_reason(control: *const ExecutionControl) -> u32 {
    (unsafe { control.as_ref() }).map_or(0, ExecutionControl::reason)
}
/// # Safety
/// Live independently owned control, without overlapping destruction. Thread safe.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_execution_request_close(control: *const ExecutionControl) -> i32 {
    boundary(|| {
        let Some(control) = (unsafe { control.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        control
            .inbox
            .request_close()
            .map_or_else(|e| e as i32, |_| 0)
    })
}
/// # Safety
/// Live control shared with an owner. May be called from any thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_execution_wake(control: *const ExecutionControl) -> i32 {
    boundary(|| {
        let Some(control) = (unsafe { control.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        control.wake().map_or_else(|error| error as i32, |_| 0)
    })
}

/// # Safety
/// Live owner Runtime and aligned writable output.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_runtime_wake_generation(
    runtime: *mut Runtime,
    out: *mut u64,
) -> i32 {
    boundary(|| {
        let Some(runtime) = (unsafe { runtime.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        if out.is_null() {
            return ErrorCode::InvalidArgument as i32;
        }
        if !runtime.is_owner() {
            return ErrorCode::WrongThread as i32;
        }
        match runtime.wake_generation() {
            Ok(generation) => {
                unsafe { out.write(generation) };
                0
            }
            Err(error) => error as i32,
        }
    })
}
/// # Safety
/// Unique control ownership; no calls may overlap destruction. Null is allowed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_execution_control_destroy(control: *mut ExecutionControl) {
    if !control.is_null() {
        unsafe {
            drop(Box::from_raw(control));
        }
    }
}
/// # Safety
/// Owner live Runtime. Stops operations only, retaining DOM for Session cleanup.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_execution_acknowledge_close(runtime: *mut Runtime) -> i32 {
    unsafe {
        super::action(runtime, |state| {
            if !state.inbox().close_requested() {
                return Err(ErrorCode::InvalidArgument);
            }
            state.stop_requested_operations();
            Ok(())
        })
    }
}
