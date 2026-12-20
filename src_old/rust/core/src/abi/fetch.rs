use super::commands::FetchOp;
use super::output;
use crate::Runtime;
/// # Safety
/// Owner runtime and writable result for this call only.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_fetch_state(
    runtime: *mut Runtime,
    op: u32,
    id: u64,
    realm: u64,
    signal: u64,
    out: *mut u64,
) -> i32 {
    unsafe {
        output(runtime, out, true, |s| {
            let f = &mut s.fetches;
            Ok(match FetchOp::try_from(op)? {
                FetchOp::Signal => f.signal(),
                FetchOp::Register => {
                    f.register(id, realm, signal);
                    1
                }
                FetchOp::Complete => f.complete(id, signal != 0).into(),
                FetchOp::Settle => f.settle(id, signal != 0),
                FetchOp::Match => f.matching(realm, signal),
            })
        })
    }
}

use super::host_actions::View;
use crate::fetch::{ResponseState, SignalState};
/// # Safety
/// The method is borrowed for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_fetch_supported(method: View, flags: u32) -> bool {
    unsafe { method.bytes() }.is_ok_and(|m| crate::fetch::supports_init(m, flags))
}
#[unsafe(no_mangle)]
pub extern "C" fn pyv8c_signal_new(id: u64) -> *mut SignalState {
    Box::into_raw(Box::new(SignalState { id, aborted: false }))
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_signal_drop(s: *mut SignalState) {
    drop(unsafe { Box::from_raw(s) })
}
#[unsafe(no_mangle)]
pub extern "C" fn pyv8c_signal_active(s: &SignalState) -> u64 {
    s.active()
}
#[unsafe(no_mangle)]
pub extern "C" fn pyv8c_signal_abort(s: &mut SignalState) -> bool {
    s.abort()
}

/// # Safety
/// The runtime belongs to this owner, inputs are borrowed for this call and
/// out is writable. Wrap the returned ID before re-entering the engine.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_response_create(
    runtime: *mut Runtime,
    realm: u64,
    status: u32,
    url: View,
    body: View,
    out: *mut u64,
) -> i32 {
    unsafe {
        output(runtime, out, false, |state| {
            let response = ResponseState {
                status,
                url: String::from_utf8_lossy(url.bytes()?).into_owned(),
                body: Some(body.bytes()?.to_vec()),
            };
            state.dom_mut().register_native(realm, response)
        })
    }
}

/// # Safety
/// Owner runtime, writable empty reply. Release through operation_reply_free.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_response_take(
    runtime: *mut Runtime,
    id: u64,
    out: *mut super::operations::OperationReply,
) -> i32 {
    use super::operations::{OperationReply, owned};
    unsafe {
        output(runtime, out, false, |state| {
            let response = state.dom_mut().native_mut::<ResponseState>(id)?;
            let body = response
                .body
                .take()
                .ok_or(crate::error::ErrorCode::AlreadySettled)?;
            let (data, data_len) = owned(body);
            Ok(OperationReply {
                data,
                data_len,
                ..Default::default()
            })
        })
    }
}
