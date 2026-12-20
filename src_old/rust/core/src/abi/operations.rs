//! Runtime ABI v4 operation tickets and owned result buffers.
use super::{action, output};
use crate::Runtime;
use crate::error::ErrorCode;
use crate::runtime::lifecycle::{DocumentToken, Handle};
use crate::scheduler::operations::{
    OperationHandle, OperationInfo, OperationKind, OperationStats, Submission,
};

pub const DOCUMENT_BOUND: u32 = 1;
#[repr(C)]
pub struct OperationOptions {
    pub target: Handle,
    pub document: DocumentToken,
    pub deadline_ns: u64,
    pub label: *const u8,
    pub label_len: usize,
    pub kind: u32,
    pub flags: u32,
}
#[repr(C)]
pub struct OperationReply {
    pub info: OperationInfo,
    pub data: *mut u8,
    pub data_len: usize,
    pub label: *mut u8,
    pub label_len: usize,
}
const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    assert!(size_of::<OperationOptions>() == 88 && align_of::<OperationOptions>() == 8);
    assert!(
        offset_of!(OperationOptions, target) == 0 && offset_of!(OperationOptions, document) == 16
    );
    assert!(
        offset_of!(OperationOptions, deadline_ns) == 56
            && offset_of!(OperationOptions, label) == 64
    );
    assert!(
        offset_of!(OperationOptions, label_len) == 72 && offset_of!(OperationOptions, kind) == 80
    );
    assert!(offset_of!(OperationOptions, flags) == 84);
    assert!(size_of::<OperationReply>() == 128 && align_of::<OperationReply>() == 8);
    assert!(offset_of!(OperationReply, info) == 0 && offset_of!(OperationReply, data) == 96);
    assert!(
        offset_of!(OperationReply, data_len) == 104 && offset_of!(OperationReply, label) == 112
    );
    assert!(offset_of!(OperationReply, label_len) == 120);
};
impl Default for OperationReply {
    fn default() -> Self {
        Self {
            info: OperationInfo::default(),
            data: std::ptr::null_mut(),
            data_len: 0,
            label: std::ptr::null_mut(),
            label_len: 0,
        }
    }
}
pub(super) unsafe fn bytes<'a>(data: *const u8, len: usize) -> Result<&'a [u8], ErrorCode> {
    if len == 0 {
        return Ok(&[]);
    }
    if data.is_null() || len > isize::MAX as usize {
        return Err(ErrorCode::InvalidArgument);
    }
    Ok(unsafe { std::slice::from_raw_parts(data, len) })
}
pub(super) fn owned(data: Vec<u8>) -> (*mut u8, usize) {
    if data.is_empty() {
        return (std::ptr::null_mut(), 0);
    }
    let len = data.len();
    (Box::into_raw(data.into_boxed_slice()) as *mut u8, len)
}

pub(super) fn reply(result: crate::scheduler::operations::TakenOperation) -> OperationReply {
    let (data, data_len) = owned(result.data);
    let (label, label_len) = owned(result.label.into_bytes());
    OperationReply {
        info: result.info,
        data,
        data_len,
        label,
        label_len,
    }
}

pub(super) unsafe fn submission(options: *const OperationOptions) -> Result<Submission, ErrorCode> {
    let options = unsafe { options.as_ref() }.ok_or(ErrorCode::InvalidArgument)?;
    let kind = match options.kind {
        1 => OperationKind::Embedder,
        2 => OperationKind::Resource,
        _ => return Err(ErrorCode::InvalidArgument),
    };
    if options.flags & !DOCUMENT_BOUND != 0 {
        return Err(ErrorCode::InvalidArgument);
    }
    let document = if options.flags & DOCUMENT_BOUND != 0 {
        Some(options.document)
    } else if options.document == DocumentToken::default() {
        None
    } else {
        return Err(ErrorCode::InvalidArgument);
    };
    let label = std::str::from_utf8(unsafe { bytes(options.label, options.label_len)? })
        .map_err(|_| ErrorCode::InvalidArgument)?
        .to_owned();
    Ok(Submission {
        target: options.target,
        document,
        deadline_ns: options.deadline_ns,
        kind,
        label,
    })
}

/// # Safety
/// Runtime must be live, without overlapping destruction; non-null output
/// pointers must be aligned writable storage. No V8 values may cross this ABI.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_operation_now_ns(runtime: *mut Runtime, out: *mut u64) -> i32 {
    unsafe { output(runtime, out, true, |state| Ok(state.operation_now_ns())) }
}
/// # Safety
/// Same Runtime/output contract as operation_now_ns. Options and label must be
/// valid borrowed storage for this call; label is UTF-8, without a terminator.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_operation_submit(
    runtime: *mut Runtime,
    options: *const OperationOptions,
    out: *mut OperationHandle,
) -> i32 {
    unsafe {
        output(runtime, out, false, |state| {
            state.submit_operation(submission(options)?)
        })
    }
}
/// # Safety
/// Same Runtime contract. Payload is borrowed ordinary bytes, copied on the
/// first accepted completion. error=0 means Completed, nonzero means Failed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_operation_finish(
    runtime: *mut Runtime,
    operation: OperationHandle,
    error: i32,
    data: *const u8,
    data_len: usize,
) -> i32 {
    unsafe {
        action(runtime, |state| {
            let data = bytes(data, data_len)?;
            state.finish_operation(operation, error, data)
        })
    }
}
/// # Safety
/// Same Runtime contract as operation_now_ns. Cancellation does not execute JS.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_operation_cancel(
    runtime: *mut Runtime,
    operation: OperationHandle,
) -> i32 {
    unsafe { action(runtime, |state| state.cancel_operation(operation)) }
}
/// # Safety
/// Same Runtime/output contract. Polling settles an invalid/expired Pending
/// ticket, but never overwrites an existing terminal outcome.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_operation_info(
    runtime: *mut Runtime,
    operation: OperationHandle,
    out: *mut OperationInfo,
) -> i32 {
    unsafe { output(runtime, out, true, |state| state.operation_info(operation)) }
}
/// # Safety
/// Same Runtime/output contract. Output must be empty storage, not a live reply.
/// Terminal take consumes the record, including when stale payload suppression
/// returns an error. Pending leaves both the record and output unchanged.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_operation_take(
    runtime: *mut Runtime,
    operation: OperationHandle,
    out: *mut OperationReply,
) -> i32 {
    unsafe {
        output(runtime, out, true, |state| {
            let result = state.take_operation(operation)?;
            Ok(reply(result))
        })
    }
}
/// # Safety
/// Same Runtime/output contract. Explicit owner-side sweep; no timer or wakeup
/// thread is created. Returns the number of newly settled Pending tickets.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_operations_sweep(runtime: *mut Runtime, out: *mut u64) -> i32 {
    unsafe { output(runtime, out, false, |state| Ok(state.sweep_operations())) }
}
/// # Safety
/// Same Runtime/output contract. Does not settle tickets; valid after close,
/// before destroy. submitted = pending + terminal + consumed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_operation_stats(
    runtime: *mut Runtime,
    out: *mut OperationStats,
) -> i32 {
    unsafe { output(runtime, out, true, |state| Ok(state.operation_stats())) }
}
/// # Safety
/// Reply must be empty or a live take result from this DLL, not a copied owner
/// or concurrently accessed storage. Frees bytes/label, not the Runtime.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_operation_reply_free(reply: *mut OperationReply) {
    let Some(reply) = (unsafe { reply.as_mut() }) else {
        return;
    };
    if !reply.data.is_null() {
        unsafe {
            drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(
                reply.data,
                reply.data_len,
            )))
        };
    }
    if !reply.label.is_null() {
        unsafe {
            drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(
                reply.label,
                reply.label_len,
            )))
        };
    }
    *reply = OperationReply::default();
}

#[cfg(test)]
mod tests;
