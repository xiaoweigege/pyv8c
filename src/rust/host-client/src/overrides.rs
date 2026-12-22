//! Explicit extensions own their callback closures until the owner destroys the
//! session. The ABI borrows the callback and does not free foreign allocations.
use crate::engine::Sink;
use std::{
    cell::Cell,
    ffi::{CString, NulError, c_char, c_void},
    panic::{AssertUnwindSafe, catch_unwind},
    ptr,
};

type Callback = unsafe extern "C" fn(*mut c_void, *const u8, usize, Sink, *mut c_void) -> i32;
#[repr(C)]
pub(crate) struct Entry {
    interface: *const c_char,
    member: *const c_char,
    kind: *const c_char,
    fixed: *const c_char,
    callback: Option<Callback>,
    data: *mut c_void,
}
const _: () = assert!(size_of::<Entry>() == 48 && std::mem::offset_of!(Entry, data) == 40);

type Extension = Box<dyn Fn(&str) -> Result<String, String> + Send>;
enum Target {
    Environment,
    Fixed(CString),
    Callback(Extension),
}

pub struct Override {
    interface: CString,
    member: CString,
    kind: CString,
    target: Target,
}
impl Override {
    fn new(
        interface: String,
        member: String,
        kind: String,
        target: Target,
    ) -> Result<Self, NulError> {
        Ok(Self {
            interface: CString::new(interface)?,
            member: CString::new(member)?,
            kind: CString::new(kind)?,
            target,
        })
    }
    /// Trace provenance only. The effective environment owns the value.
    pub fn environment(interface: String, member: String, kind: String) -> Result<Self, NulError> {
        Self::new(interface, member, kind, Target::Environment)
    }
    pub fn fixed(
        interface: String,
        member: String,
        kind: String,
        json: String,
    ) -> Result<Self, NulError> {
        Self::new(interface, member, kind, Target::Fixed(CString::new(json)?))
    }
    pub fn callback(
        interface: String,
        member: String,
        kind: String,
        f: impl Fn(&str) -> Result<String, String> + Send + 'static,
    ) -> Result<Self, NulError> {
        Self::new(interface, member, kind, Target::Callback(Box::new(f)))
    }
    pub(crate) fn entry(&self) -> Entry {
        let mut entry = Entry {
            interface: self.interface.as_ptr(),
            member: self.member.as_ptr(),
            kind: self.kind.as_ptr(),
            fixed: ptr::null(),
            callback: None,
            data: ptr::null_mut(),
        };
        match &self.target {
            Target::Environment => {}
            Target::Fixed(json) => entry.fixed = json.as_ptr(),
            Target::Callback(callback) => {
                entry.callback = Some(dispatch);
                entry.data = ptr::from_ref(callback).cast_mut().cast();
            }
        }
        entry
    }
}

thread_local! { static INVOKING:Cell<bool> = const { Cell::new(false) }; }
pub fn in_callback() -> bool {
    INVOKING.get()
}

// Host callbacks and completion notifications may run on an owner or the
// platform timer thread. Neither may synchronously wait for its own work.
pub(crate) fn callback<R>(run: impl FnOnce() -> R) -> std::thread::Result<R> {
    let parent = INVOKING.replace(true);
    let result = catch_unwind(AssertUnwindSafe(run));
    INVOKING.set(parent);
    result
}

unsafe extern "C" fn dispatch(
    data: *mut c_void,
    bytes: *const u8,
    len: usize,
    sink: Sink,
    out: *mut c_void,
) -> i32 {
    if data.is_null() || bytes.is_null() || len > isize::MAX as usize || in_callback() {
        return 1;
    }
    let result = callback(|| {
        let callback = unsafe { &*data.cast::<Extension>() };
        let args = unsafe { std::slice::from_raw_parts(bytes, len) };
        callback(std::str::from_utf8(args).map_err(|e| e.to_string())?)
    });
    let (status, result) = match result {
        Ok(Ok(reply)) => (0, reply),
        Ok(Err(message)) => (1, message),
        Err(_) => (255, "Extension panicked".to_owned()),
    };
    unsafe { sink(out, result.as_ptr(), result.len()) };
    status
}
