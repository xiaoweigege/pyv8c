//! Host ABI 16 for native clients. PyO3 and this library use the same Rust
//! host-client implementation. Neither one calls through the other.
mod config;
mod operation;
mod request;
mod session;
use pyv8c_host_client as host;
use session::Page;
use std::{
    ffi::{CStr, c_char},
    panic::{AssertUnwindSafe, catch_unwind},
};

const INVALID: i32 = 1;
const CLOSED: i32 = 4;
const PANIC: i32 = 255;
fn call(f: impl FnOnce() -> Result<(), i32>) -> i32 {
    catch_unwind(AssertUnwindSafe(f)).map_or(PANIC, |r| r.err().unwrap_or_default())
}

#[derive(Default)]
#[repr(C)]
struct Reply {
    status: i32,
    storage: u32,
    object: u64,
    data: *mut u8,
    size: usize,
}
const _: () = assert!(size_of::<Reply>() == 32 && std::mem::offset_of!(Reply, data) == 16);
impl Reply {
    fn new(status: i32, object: u64, bytes: Vec<u8>) -> Self {
        let size = bytes.len();
        let data = if size == 0 {
            std::ptr::null_mut()
        } else {
            Box::into_raw(bytes.into_boxed_slice()).cast()
        };
        Self {
            status,
            storage: 1,
            object,
            data,
            size,
        }
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn nr_reply_free(reply: Option<&mut Reply>) {
    if let Some(reply) = reply {
        let old = std::mem::take(reply);
        if !old.data.is_null() {
            unsafe {
                drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(
                    old.data, old.size,
                )))
            };
        }
    }
}
#[unsafe(no_mangle)]
extern "C" fn nr_host_abi_version() -> u32 {
    16
}
#[unsafe(no_mangle)]
unsafe extern "C" fn nr_initialize(path: *const c_char) -> i32 {
    call(|| {
        if path.is_null() {
            return Err(INVALID);
        }
        host::initialize(unsafe { CStr::from_ptr(path) }.to_owned()).map_err(|_| INVALID)
    })
}
#[unsafe(no_mangle)]
extern "C" fn nr_shutdown() -> i32 {
    call(|| host::shutdown().map_err(|_| INVALID))
}
