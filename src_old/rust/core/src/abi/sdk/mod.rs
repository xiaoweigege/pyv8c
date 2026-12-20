//! Stable SDK boundary. The directory retains groups independently of client handles.
mod engine;
mod group;
mod operation;
#[cfg(feature = "test-probes")]
mod probes;
mod submit;
use super::{boundary, config::Reply};
use crate::{
    Runtime,
    browser::{Directory, Endpoint},
    error::ErrorCode,
    resources::http::HttpSession,
};
use engine::{Entry, Platform};
use group::Group;
use pyv8c_idl::{BrowserConfig, ResolvedPlan};
use std::{
    collections::BTreeMap,
    ffi::{CStr, c_char},
    sync::{Arc, Mutex},
};
const HOST_ABI_VERSION: u32 = 16;
const INVALID: i32 = ErrorCode::InvalidArgument as i32;
const PANIC: i32 = ErrorCode::Panic as i32;
const CLOSED: i32 = ErrorCode::Closed as i32;
fn code(e: ErrorCode) -> i32 {
    e as i32
}
fn call(f: impl FnOnce() -> Result<(), i32>) -> i32 {
    boundary(|| f().err().unwrap_or(0))
}
#[unsafe(no_mangle)]
extern "C" fn nr_host_abi_version() -> u32 {
    HOST_ABI_VERSION
}
#[unsafe(no_mangle)]
unsafe extern "C" fn nr_initialize(directory: *const c_char) -> i32 {
    unsafe { engine::engine_initialize(directory) }
}
#[unsafe(no_mangle)]
extern "C" fn nr_shutdown() -> i32 {
    unsafe { engine::engine_shutdown() }
}
type Diagnostics = Mutex<BTreeMap<i32, u64>>;
struct Browser {
    dir: Directory,
    plan: Arc<ResolvedPlan>,
    platform: Mutex<Option<Platform>>,
}
impl Browser {
    fn new(plan: Arc<ResolvedPlan>) -> Result<Box<Self>, i32> {
        Ok(Box::new(Self {
            dir: Default::default(),
            plan,
            platform: Mutex::new(Some(Platform::acquire()?)),
        }))
    }
    fn diagnostics(&self, id: u64) -> Result<Arc<Diagnostics>, i32> {
        self.dir.lock().diagnostics(id).ok_or(CLOSED)
    }
    fn close(&self, id: u64) -> i32 {
        if group::on_owner() {
            return INVALID;
        }
        match self.dir.seal(id) {
            Ok(status) => {
                if id == 0 {
                    self.platform.lock().unwrap().take();
                    self.dir.finish(status)
                } else {
                    self.dir.remove(id)
                }
                status
            }
            Err(ErrorCode::AlreadySettled) => self.dir.closed_status(),
            Err(e) => code(e),
        }
    }
}
#[unsafe(no_mangle)]
extern "C" fn nr_browser_create(
    config: Option<&BrowserConfig>,
    out: Option<&mut *mut Browser>,
) -> i32 {
    call(|| {
        let out = out.ok_or(INVALID)?;
        *out = std::ptr::null_mut();
        *out = Box::into_raw(Browser::new(config.ok_or(INVALID)?.plan.clone())?);
        Ok(())
    })
}
#[unsafe(no_mangle)]
extern "C" fn nr_browser_close(b: Option<&Browser>) -> i32 {
    boundary(|| b.map_or(INVALID, |b| b.close(0)))
}
#[unsafe(no_mangle)]
unsafe extern "C" fn nr_browser_destroy(b: *mut Browser) {
    if !b.is_null() {
        boundary(|| {
            let b = unsafe { Box::from_raw(b) };
            b.close(0)
        });
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn nr_profile_create(
    b: Option<&Browser>,
    ua: *const c_char,
    language: *const c_char,
    out: Option<&mut Reply>,
) -> i32 {
    call(|| {
        let b = b.ok_or(INVALID)?;
        let out = out.ok_or(INVALID)?;
        let mut dir = b.dir.lock();
        let mut session = HttpSession::new(dir.executor().map_err(code)?);
        for (key, p) in [("user-agent", ua), ("accept-language", language)] {
            if p.is_null() {
                return Err(INVALID);
            }
            let value = unsafe { CStr::from_ptr(p) }.to_str().map_err(|_| INVALID)?;
            if !value.is_empty() {
                Arc::make_mut(&mut session.defaults).push((key.into(), value.into()))
            }
        }
        let id = dir.register(session).map_err(code)?;
        *out = Reply::new(0, id, vec![]);
        Ok(())
    })
}
#[unsafe(no_mangle)]
extern "C" fn nr_profile_close(b: Option<&Browser>, id: u64) -> i32 {
    boundary(|| {
        if id == 0 {
            INVALID
        } else {
            b.map_or(INVALID, |b| b.close(id))
        }
    })
}
#[unsafe(no_mangle)]
extern "C" fn pyv8c_record_miss(diag: &Diagnostics, id: i32) {
    let mut counts = diag.lock().unwrap_or_else(|e| e.into_inner());
    let n = counts.entry(id).or_default();
    *n = n.saturating_add(1);
}
#[unsafe(no_mangle)]
extern "C" fn nr_profile_diagnostics(
    b: Option<&Browser>,
    id: u64,
    reset: bool,
    out: Option<&mut Reply>,
) -> i32 {
    call(|| {
        let b = b.ok_or(INVALID)?;
        let out = out.ok_or(INVALID)?;
        let diag = b.diagnostics(id)?;
        let mut counts = diag.lock().unwrap();
        let report = b.plan.diagnostics(&counts);
        if reset {
            counts.clear()
        }
        *out = Reply::new(0, 0, report);
        Ok(())
    })
}
#[unsafe(no_mangle)]
unsafe extern "C" fn nr_page_create(
    b: Option<&Browser>,
    id: u64,
    entries: *const Entry,
    count: usize,
    endpoint: Option<&mut *const Group>,
    out: Option<&mut Reply>,
) -> i32 {
    call(|| {
        let endpoint = endpoint.ok_or(INVALID)?;
        *endpoint = std::ptr::null();
        let b = b.ok_or(INVALID)?;
        let out = out.ok_or(INVALID)?;
        if count > b.plan.member_count() || (count > 0 && entries.is_null()) {
            return Err(INVALID);
        }
        let items = if count == 0 {
            vec![]
        } else {
            unsafe { std::slice::from_raw_parts(entries, count) }.to_vec()
        };
        if items.iter().any(|e| !e.valid(&b.plan)) {
            return Err(INVALID);
        }
        let mut page = None;
        b.dir.create_group(id, |session| {
            let group = Group::start(b.plan.clone(), b.diagnostics(id)?, items, session.clone())?;
            page = Some(group.clone());
            Ok(group)
        })?;
        let page = page.ok_or(PANIC)?;
        *out = Reply::new(0, page.id, vec![]);
        *endpoint = Arc::into_raw(page);
        Ok(())
    })
}
#[unsafe(no_mangle)]
extern "C" fn nr_page_close(b: Option<&Browser>, id: u64, g: Option<&Group>) -> i32 {
    boundary(|| match (b, g) {
        (Some(b), Some(g)) if !g.is_owner() => b.dir.close_page(id, g.key()),
        _ => INVALID,
    })
}
#[unsafe(no_mangle)]
unsafe extern "C" fn nr_page_destroy(g: *const Group) {
    if !g.is_null() {
        unsafe { drop(Arc::from_raw(g)) }
    }
}
