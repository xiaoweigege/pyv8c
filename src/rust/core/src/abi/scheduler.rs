//! Scheduler ABI v2: endpoints own no Runtime/V8 pointer and survive Host close.
use super::{
    boundary,
    operations::{OperationReply, bytes, reply},
    output,
};
use crate::{
    Runtime,
    error::ErrorCode,
    scheduler::{OperationPort, OperationWaiter, SchedulerStats, operations::OperationHandle},
};
use std::{sync::Arc, time::Duration};
pub const SCHEDULER_ABI_VERSION: u32 = 4;

pub struct WaiterHandle(pub(super) Arc<OperationWaiter>);
#[repr(C)]
pub struct DispatchHandles {
    pub port: *mut OperationPort,
    pub waiter: *mut WaiterHandle,
}
const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    assert!(size_of::<DispatchHandles>() == 16 && align_of::<DispatchHandles>() == 8);
    assert!(offset_of!(DispatchHandles, port) == 0 && offset_of!(DispatchHandles, waiter) == 8);
    assert!(size_of::<crate::scheduler::SchedulerStats>() == 40);
    assert!(align_of::<crate::scheduler::SchedulerStats>() == 8);
    assert!(size_of::<crate::scheduler::timers::Reply>() == 32);
    assert!(align_of::<crate::scheduler::timers::Reply>() == 8);
    assert!(offset_of!(crate::scheduler::timers::Reply, id) == 24);
};

#[unsafe(no_mangle)]
pub extern "C" fn pyv8c_scheduler_abi_version() -> u32 {
    SCHEDULER_ABI_VERSION
}
/// # Safety
/// The owner supplies a live runtime and one writable result slot.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_timer(
    rt: *mut Runtime,
    op: u32,
    realm: u64,
    arg: u32,
    out: *mut crate::scheduler::timers::Reply,
) -> i32 {
    unsafe { output(rt, out, false, |state| state.timers.command(op, realm, arg)) }
}

/// # Safety
/// Live waiter, no overlapping destruction. callback/release cannot unwind or
/// call Python/V8. data is an owned ordinary-data notification token; ownership
/// transfers on every call, including rejection. release executes exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_waiter_subscribe(
    waiter: *const WaiterHandle,
    callback: unsafe extern "C" fn(usize),
    release: unsafe extern "C" fn(usize),
    data: usize,
) -> i32 {
    struct Notification {
        callback: unsafe extern "C" fn(usize),
        release: unsafe extern "C" fn(usize),
        data: usize,
    }
    impl Notification {
        fn fire(self) {
            unsafe { (self.callback)(self.data) }
        }
    }
    impl Drop for Notification {
        fn drop(&mut self) {
            unsafe { (self.release)(self.data) }
        }
    }
    let notification = Notification {
        callback,
        release,
        data,
    };
    boundary(|| {
        let Some(waiter) = (unsafe { waiter.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        waiter
            .0
            .subscribe(Box::new(move || notification.fire()))
            .map_or_else(|e| e as i32, |_| 0)
    })
}

/// # Safety
/// Live owner Runtime; out is aligned empty writable storage, not aliased.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_operation_watch(
    runtime: *mut Runtime,
    operation: OperationHandle,
    out: *mut DispatchHandles,
) -> i32 {
    unsafe {
        output(runtime, out, false, |state| {
            let (port, waiter) = state.watch_operation(operation)?;
            Ok(DispatchHandles {
                port: Box::into_raw(Box::new(port)),
                waiter: Box::into_raw(Box::new(WaiterHandle(waiter))),
            })
        })
    }
}
/// # Safety
/// Live port, not concurrently destroyed; borrowed data is valid for this call.
/// Thread-safe. Success means accepted for owner processing, not completion.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_port_finish(
    port: *const OperationPort,
    error: i32,
    data: *const u8,
    length: usize,
) -> i32 {
    boundary(|| {
        let Some(port) = (unsafe { port.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        let data = match unsafe { bytes(data, length) } {
            Ok(data) => data.to_vec(),
            Err(e) => return e as i32,
        };
        port.finish(error, data).map_or_else(|e| e as i32, |_| 0)
    })
}
/// # Safety
/// Live port with no overlapping destruction; callable from any thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_port_cancel(port: *const OperationPort) -> i32 {
    boundary(|| {
        let Some(port) = (unsafe { port.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        port.cancel().map_or_else(|e| e as i32, |_| 0)
    })
}
/// # Safety
/// Unique port ownership, no calls may overlap destruction. Null is allowed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_port_destroy(port: *mut OperationPort) {
    if !port.is_null() {
        unsafe {
            drop(Box::from_raw(port));
        }
    }
}
/// # Safety
/// Live waiter and aligned empty reply storage. No overlapping destruction.
/// Any thread may poll; only non-owner threads may block on Pending results.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_waiter_take(
    waiter: *const WaiterHandle,
    timeout_ns: u64,
    out: *mut OperationReply,
) -> i32 {
    boundary(|| {
        let Some(waiter) = (unsafe { waiter.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        if out.is_null() {
            return ErrorCode::InvalidArgument as i32;
        }
        match waiter.0.take(Duration::from_nanos(timeout_ns)) {
            Ok(result) => {
                unsafe {
                    out.write(reply(result));
                }
                0
            }
            Err(e) => e as i32,
        }
    })
}
/// # Safety
/// Unique waiter handle ownership, no calls may overlap destruction; null allowed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_waiter_destroy(waiter: *mut WaiterHandle) {
    if !waiter.is_null() {
        unsafe {
            drop(Box::from_raw(waiter));
        }
    }
}
/// # Safety
/// Live owner Runtime and aligned writable output. Waits without its state lock.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_runtime_run_one(
    runtime: *mut Runtime,
    timeout_ns: u64,
    out: *mut u32,
) -> i32 {
    boundary(|| {
        let Some(runtime) = (unsafe { runtime.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        if out.is_null() {
            return ErrorCode::InvalidArgument as i32;
        }
        match runtime.run_one(Duration::from_nanos(timeout_ns)) {
            Ok(result) => {
                unsafe {
                    out.write(result as u32);
                }
                0
            }
            Err(e) => e as i32,
        }
    })
}
/// # Safety
/// Live owner Runtime and aligned writable output. Valid after close, before destroy.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_scheduler_stats(
    runtime: *mut Runtime,
    out: *mut SchedulerStats,
) -> i32 {
    unsafe { output(runtime, out, true, |state| Ok(state.scheduler_stats())) }
}

#[cfg(test)]
mod tests;

/// # Safety
/// Live port and writable output; no concurrent destruction. Clone owns its handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_port_clone(
    port: *const OperationPort,
    out: *mut *mut OperationPort,
) -> i32 {
    boundary(|| {
        let Some(port) = (unsafe { port.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        if out.is_null() {
            return ErrorCode::InvalidArgument as i32;
        }
        unsafe {
            out.write(Box::into_raw(Box::new(port.clone())));
        }
        0
    })
}
