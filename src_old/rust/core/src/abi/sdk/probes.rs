//! Private native integration probes. Never exported in the production DLL.
use super::*;
use crate::runtime::lifecycle::Handle;
use std::ffi::c_void;
#[unsafe(no_mangle)]
extern "C" fn pyv8c_test_browser() -> *mut Browser {
    Box::into_raw(Browser::new(crate::test_plan().clone()).unwrap())
}
#[unsafe(no_mangle)]
extern "C" fn pyv8c_test_signal(g: &Group) -> i32 {
    g.signal()
}
#[unsafe(no_mangle)]
extern "C" fn pyv8c_test_join(g: &Group) -> i32 {
    g.join()
}
#[unsafe(no_mangle)]
extern "C" fn pyv8c_test_pending(g: &Group) -> bool {
    g.inbox.owner_pending()
}
type Callback = unsafe extern "C" fn(*mut c_void, *mut c_void, Handle, u64) -> i32;
#[unsafe(no_mangle)]
extern "C" fn pyv8c_test_owner(
    g: &Group,
    data: *mut c_void,
    callback: Callback,
    wait: bool,
) -> i32 {
    let data = data.expose_provenance();
    let work = move |rt: &Runtime| {
        engine::current(|s| {
            Ok(unsafe {
                callback(
                    std::ptr::with_exposed_provenance_mut(data),
                    s.raw,
                    s.root,
                    s.realm(rt)?,
                )
            })
        })
    };
    if wait {
        return g.invoke(work).unwrap_or_else(|e| e);
    }
    g.inbox
        .submit(crate::scheduler::OwnerCommand {
            deadline: 0,
            prepare: Box::new(move |rt, _| {
                let _ = work(rt);
                None
            }),
        })
        .err()
        .map_or(0, code)
}
#[unsafe(no_mangle)]
extern "C" fn pyv8c_test_slot() -> u32 {
    crate::test_plan()
        .extension_id("getter", "Document.title")
        .unwrap()
}
