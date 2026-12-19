//! Owner-local V8 lease. A command captures only data; lookup is on the owner.
use super::*;
use crate::{
    abi::{
        commands::EngineAction,
        execution::{EvaluationView, invoke_executor},
        host_actions::View,
    },
    navigation::{Decision, Response},
    runtime::{
        group::Action,
        lifecycle::{DocumentToken, Handle},
    },
};
use std::{cell::RefCell, ffi::c_void, ptr};
// Unit tests link without V8. An unexpected engine entry must fail loudly;
// the native integration target links the real implementation of every action.
macro_rules! engine_api {
    ($($vis:vis fn $name:ident($($arg:ident:$ty:ty),* $(,)?) $(-> $ret:ty)?; )*) => {
        #[cfg(not(test))]
        unsafe extern "C" { $($vis fn $name($($arg:$ty),*) $(-> $ret)?;)* }
        $(#[cfg(test)] $vis unsafe extern "C" fn $name($($arg:$ty),*) $(-> $ret)? {
            let _=($($arg,)*);
            unreachable!("engine action requires the native integration executable")
        })*
    }
}
engine_api! {
    pub(super) fn engine_initialize(dir: *const c_char) -> i32;
    pub(super) fn engine_shutdown() -> i32;
    fn engine_acquire() -> *mut c_void;
    fn engine_release(lease: *mut c_void);
    fn engine_create(
        rt: *const c_void,
        plan: *const pyv8c_idl::WindowPlan<'_>,
        diag: *const c_void,
        entries: *const Entry,
        count: usize,
        out: *mut *mut c_void,
    ) -> i32;
    fn engine_mount(engine: *mut c_void, doc: DocumentToken) -> i32;
    fn engine_destroy(engine: *mut c_void, root: Handle) -> i32;
    fn engine_execute(engine: *mut c_void, view: *const EvaluationView) -> i32;
    fn engine_apply(engine: *mut c_void, action: u32, key: u64, id: u32) -> i32;
    fn engine_fetch(
        engine: *mut c_void,
        page: Handle,
        url: View,
        deadline: u64,
        sequence: u64,
        out: *mut u64,
    ) -> i32;
    fn engine_commit(engine: *mut c_void, realm: u64, sequence: u64) -> i32;
}
pub(super) struct Platform(*mut c_void);
// Platform leases are only released through the thread-safe embedder.
unsafe impl Send for Platform {}
impl Platform {
    pub fn acquire() -> Result<Self, i32> {
        let p = unsafe { engine_acquire() };
        if p.is_null() { Err(PANIC) } else { Ok(Self(p)) }
    }
}
impl Drop for Platform {
    fn drop(&mut self) {
        unsafe { engine_release(self.0) }
    }
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Entry {
    json: *const c_char,
    frame: *const c_char,
    callback: *const c_void,
    data: *mut c_void,
    id: u32,
}
const _: () = assert!(size_of::<Entry>() == 40 && std::mem::offset_of!(Entry, id) == 32);
// Creation waits until mount or join. Strings are copied before signaling ready;
// callback data remains pinned by the client until the group has joined.
unsafe impl Send for Entry {}
impl Entry {
    pub fn valid(&self, plan: &ResolvedPlan) -> bool {
        plan.allows_override(self.id)
            && if self.callback.is_null() {
                !self.json.is_null()
            } else {
                !self.data.is_null()
            }
    }
}
pub(super) struct Session {
    pub raw: *mut c_void,
    pub root: Handle,
    pub page: Handle,
    _plan: Arc<ResolvedPlan>,
    _diag: Arc<Diagnostics>,
}
thread_local! {static CURRENT:RefCell<Option<Session>>=const{RefCell::new(None)};}
pub(super) fn current<T>(f: impl FnOnce(&Session) -> Result<T, i32>) -> Result<T, i32> {
    CURRENT.with_borrow(|slot| f(slot.as_ref().ok_or(CLOSED)?))
}
fn check(status: i32) -> Result<(), i32> {
    if status == 0 { Ok(()) } else { Err(status) }
}
impl Session {
    pub fn open(
        rt: &Runtime,
        plan: Arc<ResolvedPlan>,
        diag: Arc<Diagnostics>,
        entries: Vec<Entry>,
        network: Arc<HttpSession>,
    ) -> Result<Self, i32> {
        let (root, doc) = rt.window_state(|s| {
            let root = s.create_browser()?;
            Ok((root, s.group_document(root, network)?))
        })?;
        let mut raw = ptr::null_mut();
        unsafe {
            check(engine_create(
                ptr::from_ref(rt).cast(),
                &plan.view(),
                Arc::as_ptr(&diag).cast(),
                entries.as_ptr(),
                entries.len(),
                &mut raw,
            ))?;
        }
        let session = Self {
            raw,
            root,
            page: doc.page,
            _plan: plan,
            _diag: diag,
        };
        check(unsafe { engine_mount(raw, doc) })?;
        Ok(session)
    }
    pub fn run(mut self, rt: &Runtime, ready: impl FnOnce() -> Result<(), i32>) -> i32 {
        let raw = self.raw;
        CURRENT.with_borrow_mut(|slot| *slot = Some(self));
        let result = boundary(|| {
            ready()
                .and_then(|_| {
                    rt.drive(
                        |task, deadline| invoke_executor(Some(engine_execute), raw, task, deadline),
                        |a, k, id| current(|e| e.apply(rt, a, k, id)),
                    )
                })
                .err()
                .unwrap_or(0)
        });
        let _ = rt
            .window_state(|s| Ok(s.inbox()))
            .map(|inbox| inbox.request_close());
        self = CURRENT.take().unwrap();
        let close = self.close();
        if result == 0 || result == CLOSED {
            close
        } else {
            result
        }
    }
    fn close(&mut self) -> i32 {
        let raw = std::mem::take(&mut self.raw);
        if raw.is_null() {
            0
        } else {
            unsafe { engine_destroy(raw, self.root) }
        }
    }
    pub fn realm(&self, rt: &Runtime) -> Result<u64, i32> {
        rt.window_state(|s| {
            let doc = s.lifecycle().current_document(self.page)?;
            Ok(s.lifecycle().info(doc.document)?.realm)
        })
    }
    fn apply(&self, rt: &Runtime, a: Action, key: u64, id: u32) -> Result<(), i32> {
        let op = match a {
            Action::Collect => EngineAction::Collect,
            Action::DeliverResource => EngineAction::DeliverResource,
            Action::Timer => EngineAction::Timer,
            Action::Document => EngineAction::Document,
            Action::Navigation => return self.advance(rt, 0, 0, None),
        };
        check(unsafe { engine_apply(self.raw, op as u32, key, id) })
    }
    fn cancel(&self, key: u64) -> Result<(), i32> {
        if key == 0 {
            return Ok(());
        }
        check(unsafe { engine_apply(self.raw, EngineAction::Cancel as u32, key, 0) })
    }
    pub fn reset(&self, rt: &Runtime) -> Result<u64, i32> {
        let realm = self.realm(rt)?;
        let plan = rt.window_state(|s| s.navigate(realm, crate::navigation::Command::Reset))?;
        self.cancel(plan.cancel)?;
        check(unsafe { engine_commit(self.raw, realm, plan.sequence) })?;
        rt.window_state(|s| Ok(s.lifecycle().current_document(self.page)?.generation))
    }
    pub fn fetch(
        &self,
        rt: &Runtime,
        plan: crate::navigation::Plan,
        deadline: u64,
    ) -> Result<(), i32> {
        self.cancel(plan.cancel)?;
        if let Decision::Fetch(url, _) = plan.decision {
            let mut request = 0;
            let status = unsafe {
                engine_fetch(
                    self.raw,
                    self.page,
                    View::new(url.as_bytes()),
                    deadline,
                    plan.sequence,
                    &mut request,
                )
            };
            if status != 0 {
                self.advance(rt, plan.sequence, status, None)?;
                return Err(status);
            }
            self.cancel(
                rt.window_state(|s| Ok(s.bind_transport(0, plan.sequence, request).cancel))?,
            )?;
        }
        Ok(())
    }
    fn advance(
        &self,
        rt: &Runtime,
        seq: u64,
        error: i32,
        response: Option<Response<'_>>,
    ) -> Result<(), i32> {
        let plan = rt.window_state(|s| Ok(s.advance_navigation(seq, error, response)))?;
        self.cancel(plan.cancel)?;
        if plan.decision == Decision::Queue {
            let realm = self.realm(rt)?; // commit_web settles failed tickets itself.
            let status = unsafe { engine_commit(self.raw, realm, plan.sequence) };
            if status != 0 {
                // Also settle a failure before the adapter entered commit_web.
                rt.window_state(|s| {
                    s.finish_navigation(plan.sequence, status);
                    Ok(())
                })?;
            }
        }
        Ok(())
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn pyv8c_page_response(
    rt: &Runtime,
    seq: u64,
    error: i32,
    status: u32,
    url: View,
    body: View,
) {
    let result = boundary(|| {
        current(|e| {
            let response = if error == 0 {
                Some(Response {
                    status,
                    url: std::str::from_utf8(unsafe { url.bytes() }.map_err(code)?)
                        .map_err(|_| INVALID)?,
                    body: unsafe { body.bytes() }.map_err(code)?,
                    headers: &[],
                })
            } else {
                None
            };
            e.advance(rt, seq, error, response)
        })
        .err()
        .unwrap_or(0)
    });
    if result != 0 {
        rt.access(false, |s| {
            s.cleanup_failed(result);
            let _ = s.inbox().request_close();
            0
        });
    }
}
