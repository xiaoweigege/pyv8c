//! C ABI adapters exported by the Runtime DLL.
//!
//! Shared C++ declarations live in src/abi; each repr(C) value exported here
//! has a compile-time layout assertion against the Windows x64 contract.
//! Domain state and algorithms belong under runtime, dom, loading, and
//! scheduler, not in these adapters.

mod commands {
    include!(concat!(env!("OUT_DIR"), "/commands.rs"));
}
pub(crate) mod agents;
mod config;
pub(crate) mod dom;
mod events;
pub(crate) mod execution;
mod fetch;
mod host_actions;
pub(crate) mod lifecycle;
mod loading;
mod navigation;
pub(crate) mod operations;
pub(crate) mod resources;
pub(crate) mod runtime;
pub(crate) mod scheduler;
mod sdk;

use crate::Runtime;
use crate::error::ErrorCode;
use crate::runtime::State;

pub(crate) unsafe fn output<T>(
    runtime: *mut Runtime,
    out: *mut T,
    allow_closed: bool,
    operation: impl FnOnce(&mut State) -> Result<T, ErrorCode>,
) -> i32 {
    boundary(|| {
        let Some(runtime) = (unsafe { runtime.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        if out.is_null() {
            return ErrorCode::InvalidArgument as i32;
        }
        runtime.access(allow_closed, |state| match operation(state) {
            Ok(value) => {
                unsafe { out.write(value) };
                0
            }
            Err(status) => status as i32,
        })
    })
}
pub(crate) unsafe fn action(
    runtime: *mut Runtime,
    operation: impl FnOnce(&mut State) -> Result<(), ErrorCode>,
) -> i32 {
    boundary(|| {
        let Some(runtime) = (unsafe { runtime.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        runtime.access(false, |state| {
            operation(state).map_or_else(|e| e as i32, |_| 0)
        })
    })
}

pub(crate) fn boundary(operation: impl FnOnce() -> i32) -> i32 {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(operation))
        .unwrap_or(ErrorCode::Panic as i32)
}
