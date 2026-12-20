//! Counter/add probes are compiled only for tests or the explicit test-probes feature.
use crate::Runtime;
use crate::abi::{action, output};
use crate::error::ErrorCode;
use std::collections::HashMap;

#[derive(Default)]
pub(crate) struct CounterStore {
    next_id: u64,
    objects: HashMap<u64, i32>,
    pub realm_closes: HashMap<u64, u64>,
    created: u64,
    released: u64,
}
#[repr(C)]
#[derive(Default)]
pub struct CounterStats {
    pub created: u64,
    pub released: u64,
    pub live: u64,
}
impl CounterStore {
    fn create(&mut self, value: i32) -> Result<u64, ErrorCode> {
        let id = self.next_id.checked_add(1).ok_or(ErrorCode::Overflow)?;
        self.objects.insert(id, value);
        self.next_id = id;
        self.created += 1;
        Ok(id)
    }
    fn read(&self, id: u64) -> Result<i32, ErrorCode> {
        self.objects
            .get(&id)
            .copied()
            .ok_or(ErrorCode::UnknownObject)
    }
    fn release(&mut self, id: u64) -> Result<(), ErrorCode> {
        self.objects.remove(&id).ok_or(ErrorCode::UnknownObject)?;
        self.released += 1;
        Ok(())
    }
    pub fn clear(&mut self) {
        self.released += self.objects.len() as u64;
        self.objects.clear();
    }
    fn stats(&self) -> CounterStats {
        CounterStats {
            created: self.created,
            released: self.released,
            live: self.objects.len() as u64,
        }
    }
}
/// # Safety
/// Output must be aligned writable storage for one i32.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_runtime_add_i32(left: i32, right: i32, out: *mut i32) -> i32 {
    crate::abi::boundary(|| {
        if out.is_null() {
            return ErrorCode::InvalidArgument as i32;
        }
        let Some(value) = left.checked_add(right) else {
            return ErrorCode::Overflow as i32;
        };
        unsafe { out.write(value) };
        0
    })
}
/// # Safety
/// Runtime must be live, without overlapping destroy; output must be aligned writable storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_runtime_counter_create(
    runtime: *mut Runtime,
    value: i32,
    out: *mut u64,
) -> i32 {
    unsafe {
        output(runtime, out, false, |state| {
            state.probes_mut().create(value)
        })
    }
}
/// # Safety
/// Same contract as counter_create.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_runtime_counter_read(
    runtime: *mut Runtime,
    id: u64,
    out: *mut i32,
) -> i32 {
    unsafe { output(runtime, out, false, |state| state.probes_mut().read(id)) }
}
/// # Safety
/// Runtime must be live, without overlapping destroy.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_runtime_counter_release(runtime: *mut Runtime, id: u64) -> i32 {
    unsafe { action(runtime, |state| state.probes_mut().release(id)) }
}
/// # Safety
/// Same storage contract as counter_create. May be called after close, before destroy.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_runtime_stats(runtime: *mut Runtime, out: *mut CounterStats) -> i32 {
    unsafe { output(runtime, out, true, |state| Ok(state.probes_mut().stats())) }
}

/// # Safety
/// Requires a live owner runtime and writable output for one count.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_test_realm_closes(
    runtime: *mut Runtime,
    realm: u64,
    out: *mut u64,
) -> i32 {
    unsafe {
        output(runtime, out, false, |state| {
            Ok(*state.probes_mut().realm_closes.get(&realm).unwrap_or(&0))
        })
    }
}

/// # Safety
/// Runtime is live on its owner thread, outside the production driver.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_test_next_resource(runtime: &Runtime) -> u64 {
    runtime
        .ready_resources
        .borrow_mut()
        .pop_front()
        .unwrap_or(0)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::abi::boundary;
    use crate::abi::runtime::*;
    use std::thread;

    #[test]
    fn runtime_status_values_are_stable_for_the_c_header() {
        assert_eq!(ErrorCode::Ok as i32, 0);
        assert_eq!(ErrorCode::InvalidArgument as i32, 1);
        assert_eq!(ErrorCode::Overflow as i32, 2);
        assert_eq!(ErrorCode::WrongThread as i32, 3);
        assert_eq!(ErrorCode::Closed as i32, 4);
        assert_eq!(ErrorCode::UnknownObject as i32, 5);
        assert_eq!(ErrorCode::InvalidCharacter as i32, 6);
        assert_eq!(ErrorCode::HierarchyRequest as i32, 7);
        assert_eq!(ErrorCode::NotFound as i32, 8);
        assert_eq!(ErrorCode::Syntax as i32, 9);
        assert_eq!(ErrorCode::NotSupported as i32, 10);
        assert_eq!(ErrorCode::StaleDocument as i32, 11);
        assert_eq!(ErrorCode::Pending as i32, 12);
        assert_eq!(ErrorCode::AlreadySettled as i32, 13);
        assert_eq!(ErrorCode::TimedOut as i32, 14);
        assert_eq!(ErrorCode::ProviderFailure as i32, 15);
        assert_eq!(ErrorCode::Panic as i32, 255);
    }

    #[test]
    fn counter_stats_layout_matches_probe_header() {
        use std::mem::{align_of, offset_of, size_of};
        assert_eq!(size_of::<CounterStats>(), 24);
        assert_eq!(align_of::<CounterStats>(), 8);
        assert_eq!(offset_of!(CounterStats, created), 0);
        assert_eq!(offset_of!(CounterStats, released), 8);
        assert_eq!(offset_of!(CounterStats, live), 16);
    }

    #[test]
    fn c_abi_adds_values_and_reports_invalid_inputs() {
        unsafe {
            let mut result = 0;
            assert_eq!(pyv8c_runtime_add_i32(19, 23, &mut result), 0);
            assert_eq!(result, 42);
            assert_eq!(pyv8c_runtime_add_i32(i32::MAX, 1, &mut result), 2);
            assert_eq!(pyv8c_runtime_add_i32(1, 2, std::ptr::null_mut()), 1);
            assert_eq!(pyv8c_runtime_abi_version(), 4);
        }
    }

    #[test]
    fn panic_is_converted_to_an_error_status_at_the_boundary() {
        assert_eq!(boundary(|| panic!("test panic")), 255);
        assert_eq!(boundary(|| 0), 0);
    }

    #[test]
    fn runtime_rejects_stale_ids_and_closed_operations() {
        unsafe {
            let runtime = pyv8c_runtime_create();
            assert!(!runtime.is_null());
            let mut id = 0;
            assert_eq!(pyv8c_runtime_counter_create(runtime, 42, &mut id), 0);
            let mut value = -1;
            assert_eq!(pyv8c_runtime_counter_read(runtime, id, &mut value), 0);
            assert_eq!(value, 42);
            assert_eq!(pyv8c_runtime_counter_release(runtime, id), 0);
            assert_eq!(
                pyv8c_runtime_counter_release(runtime, id),
                ErrorCode::UnknownObject as i32
            );
            assert_eq!(
                pyv8c_runtime_counter_read(runtime, id, &mut value),
                ErrorCode::UnknownObject as i32
            );
            let stale = id;
            assert_eq!(pyv8c_runtime_counter_create(runtime, 7, &mut id), 0);
            assert_ne!(stale, id);
            assert_eq!(pyv8c_runtime_close(runtime), 0);
            assert_eq!(pyv8c_runtime_close(runtime), 0);
            assert_eq!(
                pyv8c_runtime_counter_read(runtime, id, &mut value),
                ErrorCode::Closed as i32
            );
            assert_eq!(
                pyv8c_runtime_counter_create(runtime, 1, &mut id),
                ErrorCode::Closed as i32
            );
            let mut stats = CounterStats::default();
            assert_eq!(pyv8c_runtime_stats(runtime, &mut stats), 0);
            assert_eq!((stats.created, stats.released, stats.live), (2, 2, 0));
            assert_eq!(pyv8c_runtime_destroy(runtime), 0);
        }
    }

    #[test]
    fn wrong_thread_is_rejected_without_destroying_the_owner() {
        let address = pyv8c_runtime_create() as usize;
        thread::spawn(move || unsafe {
            let runtime = address as *mut Runtime;
            let mut id = 0;
            assert_eq!(
                pyv8c_runtime_counter_create(runtime, 1, &mut id),
                ErrorCode::WrongThread as i32
            );
            assert_eq!(pyv8c_runtime_close(runtime), ErrorCode::WrongThread as i32);
            assert_eq!(
                pyv8c_runtime_destroy(runtime),
                ErrorCode::WrongThread as i32
            );
        })
        .join()
        .unwrap();
        unsafe {
            let runtime = address as *mut Runtime;
            let mut id = 0;
            assert_eq!(pyv8c_runtime_counter_create(runtime, 1, &mut id), 0);
            assert_eq!(pyv8c_runtime_destroy(runtime), 0);
        }
    }
}
