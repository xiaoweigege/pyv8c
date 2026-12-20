//! Runtime allocation and shutdown ABI.
use super::boundary;
use crate::{Runtime, error::ErrorCode};
pub const RUNTIME_ABI_VERSION: u32 = 4;
#[unsafe(no_mangle)]
pub extern "C" fn pyv8c_runtime_abi_version() -> u32 {
    RUNTIME_ABI_VERSION
}
#[unsafe(no_mangle)]
pub extern "C" fn pyv8c_runtime_create() -> *mut Runtime {
    std::panic::catch_unwind(|| Box::into_raw(Box::new(Runtime::new())))
        .unwrap_or(std::ptr::null_mut())
}
/// # Safety
/// Pointer must reference a live Runtime, without concurrent destruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_runtime_close(runtime: *mut Runtime) -> i32 {
    boundary(|| {
        let Some(runtime) = (unsafe { runtime.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        runtime.shutdown()
    })
}
/// # Safety
/// Pointer must be uniquely owned and live; no calls may overlap destruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_runtime_destroy(runtime: *mut Runtime) -> i32 {
    boundary(|| {
        let Some(value) = (unsafe { runtime.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        if !value.is_owner() {
            return ErrorCode::WrongThread as i32;
        }
        if value.in_provider_callback() || value.is_pumping() {
            return ErrorCode::InvalidArgument as i32;
        }
        let status = value.shutdown();
        unsafe {
            drop(Box::from_raw(runtime));
        }
        status
    })
}
