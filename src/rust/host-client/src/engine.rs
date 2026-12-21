//! The owner alone may create, evaluate or drop a session. The only shared
//! capability is an interrupt, borrowed while the current ticket is published.
use std::ffi::{CStr, c_char, c_void};
use std::ptr::NonNull;
use std::time::Duration;

use crate::overrides::{Entry, Override};
pub(crate) type Sink = unsafe extern "C" fn(*mut c_void, *const u8, usize);
unsafe extern "C" {
    pub fn nr_engine_abi() -> u32;
    pub fn nr_engine_validate_idl(idl: *const u8, len: usize, sink: Sink, data: *mut c_void)
    -> i32;
    pub fn nr_engine_catalog_idl(idl: *const u8, len: usize, sink: Sink, data: *mut c_void) -> i32;
    pub fn nr_engine_initialize(directory: *const c_char) -> i32;
    pub fn nr_engine_shutdown() -> i32;
    fn nr_engine_create(
        idl: *const u8,
        idl_len: usize,
        environment: *const c_char,
        entries: *const Entry,
        count: usize,
        out: *mut *mut c_void,
        sink: Sink,
        data: *mut c_void,
    ) -> i32;
    fn nr_engine_eval(
        page: *mut c_void,
        source: *const u8,
        len: usize,
        filename: *const u8,
        filename_len: usize,
        sink: Sink,
        data: *mut c_void,
    ) -> i32;
    fn nr_engine_diagnostics(page: *mut c_void, reset: bool, sink: Sink, data: *mut c_void) -> i32;
    fn nr_engine_trace(
        page: *mut c_void,
        command: *const u8,
        len: usize,
        sink: Sink,
        data: *mut c_void,
    ) -> i32;
    fn nr_engine_task_wait(page: *mut c_void) -> u64;
    fn nr_engine_resources(
        page: *mut c_void,
        emit: unsafe extern "C" fn(*mut c_void, u64, *const u8, usize, *const u8, usize),
        data: *mut c_void,
    ) -> bool;
    fn nr_engine_resource_complete(
        page: *mut c_void,
        ticket: u64,
        meta: *const u8,
        meta_len: usize,
        body: *const u8,
        body_len: usize,
    ) -> bool;
    fn nr_engine_task_run(page: *mut c_void, sink: Sink, data: *mut c_void) -> i32;
    fn nr_engine_interrupt(page: *mut c_void);
    fn nr_engine_reset(page: *mut c_void);
    #[cfg(feature = "navigation")]
    fn nr_engine_script(
        page: *mut c_void,
        source: *const u8,
        len: usize,
        filename: *const u8,
        filename_len: usize,
        sink: Sink,
        data: *mut c_void,
    ) -> i32;
    fn nr_engine_destroy(page: *mut c_void);
    #[cfg(feature = "navigation")]
    fn nr_engine_commit(
        page: *mut c_void,
        bytes: *const u8,
        len: usize,
        elapsed_ns: u64,
        sink: Sink,
        data: *mut c_void,
    ) -> i32;
    #[cfg(feature = "navigation")]
    fn nr_engine_ready(page: *mut c_void, state: i32, sink: Sink, data: *mut c_void) -> i32;
    #[cfg(feature = "navigation")]
    fn nr_engine_event(
        page: *mut c_void,
        window: bool,
        name: *const c_char,
        bubbles: bool,
        sink: Sink,
        data: *mut c_void,
    ) -> i32;
}

pub(crate) unsafe extern "C" fn collect(data: *mut c_void, text: *const u8, size: usize) {
    if size != 0 {
        let bytes = unsafe { std::slice::from_raw_parts(text, size) };
        let output = unsafe { &mut *data.cast::<String>() };
        *output = String::from_utf8_lossy(bytes).into_owned();
    }
}

pub(crate) enum TaskWait {
    Resources,
    Deadline(Duration),
    Idle,
}

pub(crate) struct Resource {
    pub ticket: u64,
    pub meta: Vec<u8>,
    pub body: Vec<u8>,
}

pub(crate) enum TaskError {
    Terminated,
    Failed(String),
}

pub struct Session(NonNull<c_void>, Vec<Override>);
pub struct Interrupt(NonNull<c_void>);
// The owner unpublishes this under the same mutex before resetting or dropping
// the session. V8 explicitly permits TerminateExecution from another thread.
unsafe impl Send for Interrupt {}
impl Interrupt {
    pub fn terminate(&self) {
        unsafe { nr_engine_interrupt(self.0.as_ptr()) }
    }
}

impl Session {
    pub fn open(
        idl: &[u8],
        environment: Option<&CStr>,
        overrides: Vec<Override>,
    ) -> Result<Self, String> {
        let entries: Vec<_> = overrides.iter().map(Override::entry).collect();
        let mut out = std::ptr::null_mut();
        let mut text = String::new();
        let status = unsafe {
            nr_engine_create(
                idl.as_ptr(),
                idl.len(),
                environment.map_or(std::ptr::null(), CStr::as_ptr),
                entries.as_ptr(),
                entries.len(),
                &mut out,
                collect,
                std::ptr::from_mut(&mut text).cast(),
            )
        };
        if status != 0 {
            return Err(format!("Realm creation failed ({status}): {text}"));
        }
        NonNull::new(out)
            .map(|handle| Self(handle, overrides))
            .ok_or_else(|| "Empty session".into())
    }
    pub fn interrupt(&self) -> Interrupt {
        Interrupt(self.0)
    }
    pub fn diagnostics(&self, reset: bool) -> Result<String, String> {
        self.call(|p, sink, data| unsafe { nr_engine_diagnostics(p, reset, sink, data) })
    }
    pub fn trace(&self, command: &str) -> Result<String, String> {
        self.call(|p, sink, data| unsafe {
            nr_engine_trace(p, command.as_ptr(), command.len(), sink, data)
        })
    }
    pub fn task_wait(&self) -> TaskWait {
        match unsafe { nr_engine_task_wait(self.0.as_ptr()) } {
            u64::MAX => TaskWait::Idle,
            n if n == u64::MAX - 1 => TaskWait::Resources,
            nanos => TaskWait::Deadline(Duration::from_nanos(nanos)),
        }
    }
    // Commands are borrowed only during emit. Never start I/O or call back
    // into the engine with its pending command buffer still borrowed.
    pub fn resources(&self) -> Option<Vec<Resource>> {
        unsafe extern "C" fn emit(
            data: *mut c_void,
            ticket: u64,
            meta: *const u8,
            meta_len: usize,
            body: *const u8,
            body_len: usize,
        ) {
            let out = unsafe { &mut *data.cast::<Vec<Resource>>() };
            let copy = |data: *const u8, len: usize| {
                if len == 0 {
                    Vec::new()
                } else {
                    unsafe { std::slice::from_raw_parts(data, len) }.to_vec()
                }
            };
            out.push(Resource {
                ticket,
                meta: copy(meta, meta_len),
                body: copy(body, body_len),
            });
        }
        let mut batch = Vec::new();
        let ok = unsafe {
            nr_engine_resources(self.0.as_ptr(), emit, std::ptr::from_mut(&mut batch).cast())
        };
        ok.then_some(batch)
    }
    pub fn resource_complete(&self, ticket: u64, meta: &[u8], body: &[u8]) -> bool {
        unsafe {
            nr_engine_resource_complete(
                self.0.as_ptr(),
                ticket,
                meta.as_ptr(),
                meta.len(),
                body.as_ptr(),
                body.len(),
            )
        }
    }
    pub fn run_task(&self) -> Result<(), TaskError> {
        let (status, text) =
            self.invoke(|p, sink, data| unsafe { nr_engine_task_run(p, sink, data) });
        match status {
            0 => Ok(()),
            2 => Err(TaskError::Terminated),
            _ => Err(TaskError::Failed(text)),
        }
    }
    pub fn reset(&self) {
        unsafe { nr_engine_reset(self.0.as_ptr()) }
    }
    #[cfg(feature = "navigation")]
    pub fn commit(&self, snapshot: &[u8], elapsed: Duration) -> Result<String, String> {
        self.call(|p, sink, data| unsafe {
            nr_engine_commit(
                p,
                snapshot.as_ptr(),
                snapshot.len(),
                elapsed.as_nanos() as u64,
                sink,
                data,
            )
        })
    }
    #[cfg(feature = "navigation")]
    pub fn ready(&self, state: i32) -> Result<String, String> {
        self.call(|p, sink, data| unsafe { nr_engine_ready(p, state, sink, data) })
    }
    #[cfg(feature = "navigation")]
    pub fn event(&self, window: bool, name: &CStr, bubbles: bool) -> Result<String, String> {
        self.call(|p, sink, data| unsafe {
            nr_engine_event(p, window, name.as_ptr(), bubbles, sink, data)
        })
    }
    #[cfg(feature = "navigation")]
    pub fn execute(&self, source: &str, filename: &str) -> Result<String, String> {
        self.call(|p, sink, data| unsafe {
            nr_engine_script(
                p,
                source.as_ptr(),
                source.len(),
                filename.as_ptr(),
                filename.len(),
                sink,
                data,
            )
        })
    }
    pub fn evaluate(&self, source: &str, filename: &str) -> Result<String, String> {
        self.call(|p, sink, data| unsafe {
            nr_engine_eval(
                p,
                source.as_ptr(),
                source.len(),
                filename.as_ptr(),
                filename.len(),
                sink,
                data,
            )
        })
    }
    fn invoke(&self, run: impl FnOnce(*mut c_void, Sink, *mut c_void) -> i32) -> (i32, String) {
        let mut text = String::new();
        let status = run(
            self.0.as_ptr(),
            collect,
            std::ptr::from_mut(&mut text).cast(),
        );
        (status, text)
    }
    fn call(
        &self,
        run: impl FnOnce(*mut c_void, Sink, *mut c_void) -> i32,
    ) -> Result<String, String> {
        let (status, text) = self.invoke(run);
        match status {
            0 => Ok(text),
            #[cfg(feature = "navigation")]
            3 => Ok(text),
            2 => Err("JavaScript execution was terminated".into()),
            _ => Err(format!("JavaScript evaluation failed ({status}): {text}")),
        }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        unsafe { nr_engine_destroy(self.0.as_ptr()) }
        self.1.clear();
    }
}
