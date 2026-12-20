//! Synchronous owner-only adapters. The callback table and spans are borrowed.
use super::{
    boundary,
    host_actions::{self, Executor, View},
};
use crate::{
    Runtime,
    error::ErrorCode,
    loading::{Action, Fetch},
    runtime::{
        documents::{DocumentHost, Turn},
        host_actions::Outcome,
    },
};
use std::ffi::c_void;
#[repr(C)]
pub struct Host {
    context: *mut c_void,
    effect: unsafe extern "C" fn(*mut c_void, u32, u64) -> i32,
    frame: unsafe extern "C" fn(*mut c_void, *const super::navigation::Reply) -> i32,
    execute: Executor,
    fetch: unsafe extern "C" fn(*mut c_void, u64, u64, u64, View, View, *mut u64) -> i32,
    queue: unsafe extern "C" fn(*mut c_void, u64, u64) -> i32,
    cancel: unsafe extern "C" fn(*mut c_void, *const u64, usize) -> i32,
    open: unsafe extern "C" fn(*mut c_void, *const super::navigation::Reply, *mut u64) -> i32,
    install: unsafe extern "C" fn(*mut c_void, *const super::navigation::Reply, u64) -> i32,
}
const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    assert!(size_of::<Host>() == 72 && align_of::<Host>() == 8);
    assert!(
        offset_of!(Host, context) == 0
            && offset_of!(Host, effect) == 8
            && offset_of!(Host, frame) == 16
            && offset_of!(Host, execute) == 24
            && offset_of!(Host, fetch) == 32
            && offset_of!(Host, queue) == 40
            && offset_of!(Host, cancel) == 48
            && offset_of!(Host, open) == 56
            && offset_of!(Host, install) == 64
    );
};
impl DocumentHost for Host {
    fn execute(&self, realm: u64, action: Action) -> Outcome {
        host_actions::invoke(realm, action, self.execute, self.context)
    }
    fn fetch(&self, realm: u64, deadline: u64, fetch: &Fetch) -> Result<u64, i32> {
        let mut request = 0;
        let status = unsafe {
            (self.fetch)(
                self.context,
                realm,
                deadline,
                fetch.node,
                View::new(fetch.url.as_bytes()),
                View::new(fetch.base.as_bytes()),
                &mut request,
            )
        };
        if status == 0 {
            Ok(request)
        } else {
            Err(status)
        }
    }
    fn queue(&self, realm: u64, deadline: u64) -> i32 {
        unsafe { (self.queue)(self.context, realm, deadline) }
    }
    fn cancel(&self, requests: &[u64]) -> i32 {
        unsafe { (self.cancel)(self.context, requests.as_ptr(), requests.len()) }
    }
}
// All entries require a live owner runtime and a fully initialized, non-unwinding host.
unsafe fn with_host(
    rt: *mut Runtime,
    host: *const Host,
    f: impl FnOnce(&Runtime, &Host) -> i32,
) -> i32 {
    boundary(
        || match (unsafe { rt.as_ref() }, unsafe { host.as_ref() }) {
            (Some(rt), Some(host)) => f(rt, host),
            _ => ErrorCode::InvalidArgument as i32,
        },
    )
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_web_install(rt: *mut Runtime, host: *const Host, realm: u64) -> i32 {
    unsafe {
        with_host(rt, host, |rt, h| {
            rt.install_root(h, realm).map_or_else(|e| e, |_| 0)
        })
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_web_commit(
    rt: *mut Runtime,
    host: *const Host,
    realm: u64,
    node: u64,
    sequence: u64,
    out: *mut u64,
) -> i32 {
    if out.is_null() {
        return ErrorCode::InvalidArgument as i32;
    }
    unsafe {
        with_host(rt, host, |rt, h| {
            match rt.commit_web(h, realm, node, sequence) {
                Ok(next) => {
                    out.write(next);
                    0
                }
                Err(e) => e,
            }
        })
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_document_drive(
    rt: *mut Runtime,
    host: *const Host,
    realm: u64,
    turn: u32,
) -> i32 {
    let turn = match turn {
        1 => Turn::Schedule,
        2 => Turn::Resume,
        _ => return ErrorCode::InvalidArgument as i32,
    };
    unsafe { with_host(rt, host, |rt, h| rt.drive_document(h, realm, turn)) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_document_response(
    rt: *mut Runtime,
    host: *const Host,
    realm: u64,
    node: u64,
    status: u32,
    url: View,
    body: View,
) -> i32 {
    unsafe {
        with_host(rt, host, |rt, h| {
            let result = rt.access(false, |s| {
                let mut deliver =
                    || s.document_response(realm, node, status, url.bytes()?, body.bytes()?);
                deliver().map_or_else(|e| e as i32, |_| 0)
            });
            if result != 0 {
                rt.finish_document(h, realm, result, false)
            } else {
                0
            }
        })
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_web_cleanup(
    rt: *mut Runtime,
    host: *const Host,
    realm: u64,
    detach: bool,
) -> i32 {
    unsafe { with_host(rt, host, |rt, h| rt.close_web(h, realm, detach)) }
}
impl crate::runtime::web::WebHost for Host {
    fn open_window(&self, plan: &crate::navigation::Plan) -> Result<u64, i32> {
        let reply = super::navigation::Reply::borrowed(plan, false);
        let mut id = 0;
        let status = unsafe { (self.open)(self.context, &reply, &mut id) };
        if status != 0 {
            Err(status)
        } else if id == 0 {
            Err(ErrorCode::Panic as i32)
        } else {
            Ok(id)
        }
    }
    fn install(&self, plan: &crate::navigation::Plan, document: u64, same: bool) -> i32 {
        let reply = super::navigation::Reply::borrowed(plan, same);
        unsafe { (self.install)(self.context, &reply, document) }
    }
    fn effect(&self, op: crate::runtime::web::Effect, realm: u64) -> i32 {
        unsafe { (self.effect)(self.context, op as u32, realm) }
    }
    fn frame(&self, plan: &crate::navigation::Plan) -> i32 {
        let reply = super::navigation::Reply::borrowed(plan, false);
        unsafe { (self.frame)(self.context, &reply) }
    }
}
