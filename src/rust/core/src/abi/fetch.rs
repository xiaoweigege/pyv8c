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
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_response_new(
    status: u32,
    url: View,
    body: View,
) -> *mut ResponseState {
    let (Ok(url), Ok(body)) = (unsafe { url.bytes() }, unsafe { body.bytes() }) else {
        return std::ptr::null_mut();
    };
    Box::into_raw(Box::new(ResponseState {
        status,
        url: url.to_vec(),
        body: body.to_vec(),
        used: false,
    }))
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_response_drop(s: *mut ResponseState) {
    drop(unsafe { Box::from_raw(s) })
}
#[unsafe(no_mangle)]
pub extern "C" fn pyv8c_response_status(s: &ResponseState) -> u32 {
    s.status
}
#[unsafe(no_mangle)]
pub extern "C" fn pyv8c_response_url(s: &ResponseState) -> View {
    View::new(&s.url)
}
#[unsafe(no_mangle)]
pub extern "C" fn pyv8c_response_used(s: &ResponseState) -> bool {
    s.used
}
#[unsafe(no_mangle)]
pub extern "C" fn pyv8c_response_take(s: &mut ResponseState, out: &mut View) -> bool {
    if let Some(bytes) = s.consume() {
        *out = View::new(bytes);
        true
    } else {
        false
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn pyv8c_response_release_body(s: &mut ResponseState) {
    s.body = Vec::new();
}
