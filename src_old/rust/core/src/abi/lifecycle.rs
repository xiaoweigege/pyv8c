//! Typed lifecycle entry points. All output storage is caller-owned. No V8 or
//! callbacks execute under the Runtime lock; failed calls leave outputs intact.
use super::{action, output};
use crate::Runtime;
use crate::runtime::lifecycle::{DocumentToken, GraphStats, Handle, ObjectInfo};

/// # Safety
/// Runtime must be live, with no overlapping destruction. Output pointers must
/// be aligned writable storage, not aliasing Runtime state or another input.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_browser_create(runtime: *mut Runtime, out: *mut Handle) -> i32 {
    unsafe { output(runtime, out, false, |s| s.create_browser()) }
}
/// # Safety
/// Same Runtime/output contract as browser_create.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_profile_create(
    runtime: *mut Runtime,
    browser: Handle,
    out: *mut Handle,
) -> i32 {
    unsafe { output(runtime, out, false, |s| s.create_profile(browser)) }
}
/// # Safety
/// Same Runtime/output contract as browser_create.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_page_create(
    runtime: *mut Runtime,
    profile: Handle,
    out: *mut Handle,
) -> i32 {
    unsafe { output(runtime, out, false, |s| s.create_page(profile)) }
}
/// # Safety
/// Same Runtime/output contract as browser_create.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_page_document(
    runtime: *mut Runtime,
    page: Handle,
    out: *mut DocumentToken,
) -> i32 {
    unsafe {
        output(runtime, out, false, |s| {
            s.lifecycle().current_document(page)
        })
    }
}
/// # Safety
/// Same Runtime/output contract as browser_create. This is an atomic generation
/// transition, not a fetch/parser operation; expected must still be current.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_page_replace_document(
    runtime: *mut Runtime,
    expected: DocumentToken,
    out: *mut DocumentToken,
) -> i32 {
    unsafe { output(runtime, out, false, |s| s.replace_document(expected)) }
}
/// # Safety
/// Runtime must be live with no overlapping destruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_document_validate(
    runtime: *mut Runtime,
    token: DocumentToken,
) -> i32 {
    unsafe { action(runtime, |s| s.lifecycle().validate(token)) }
}
/// # Safety
/// Runtime must be live. Realm IDs must be allocated by the associated Host.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_document_bind_realm(
    runtime: *mut Runtime,
    token: DocumentToken,
    realm: u64,
) -> i32 {
    unsafe { action(runtime, |s| s.bind_realm(token, realm)) }
}
/// # Safety
/// Same Runtime contract as document_bind_realm.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_document_unbind_realm(
    runtime: *mut Runtime,
    token: DocumentToken,
    realm: u64,
) -> i32 {
    unsafe { action(runtime, |s| s.unbind_realm(token, realm)) }
}
/// # Safety
/// Same Runtime contract as document_validate. Only Browser/Profile/Page can be
/// explicitly closed. Document lifetime follows its Page's generation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_object_close(runtime: *mut Runtime, object: Handle) -> i32 {
    unsafe { action(runtime, |s| s.close_object(object)) }
}
/// # Safety
/// Same Runtime/output contract as browser_create.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_object_info(
    runtime: *mut Runtime,
    object: Handle,
    out: *mut ObjectInfo,
) -> i32 {
    unsafe { output(runtime, out, false, |s| s.lifecycle().info(object)) }
}
/// # Safety
/// Same Runtime/output contract as browser_create. Stats remain queryable after
/// Runtime close (but never after destroy).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_lifecycle_stats(runtime: *mut Runtime, out: *mut GraphStats) -> i32 {
    unsafe { output(runtime, out, true, |s| Ok(s.lifecycle().stats())) }
}

#[cfg(test)]
mod tests;
