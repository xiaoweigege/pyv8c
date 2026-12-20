use super::*;
use crate::abi::{lifecycle::*, operations::*, runtime::*};
use crate::runtime::lifecycle::{DocumentToken, Handle};
use crate::scheduler::operations::*;
use std::{
    mem::{align_of, offset_of, size_of},
    sync::{Arc, Barrier},
    thread,
};

#[test]
fn waiter_notification_before_after_completion_rejection_and_release() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Counts {
        fired: AtomicUsize,
        released: AtomicUsize,
    }
    unsafe extern "C" fn notify(data: usize) {
        unsafe { &*(data as *const Counts) }
            .fired
            .fetch_add(1, Ordering::SeqCst);
    }
    unsafe extern "C" fn release(data: usize) {
        unsafe { &*(data as *const Counts) }
            .released
            .fetch_add(1, Ordering::SeqCst);
    }
    for early in [true, false] {
        for _ in 0..5 {
            let mut fixture = Fixture::new();
            let (_, port, waiter) = fixture.watch(1, 0);
            let counts = Counts {
                fired: AtomicUsize::new(0),
                released: AtomicUsize::new(0),
            };
            let pointer = &counts as *const Counts as usize;
            unsafe {
                if early {
                    assert_eq!(pyv8c_waiter_subscribe(waiter, notify, release, pointer), 0);
                }
                assert_eq!(pyv8c_port_finish(port, 0, b"ok".as_ptr(), 2), 0);
                fixture.run(0);
                if !early {
                    assert_eq!(pyv8c_waiter_subscribe(waiter, notify, release, pointer), 0);
                }
                assert_eq!(counts.fired.load(Ordering::SeqCst), 1);
                assert_eq!(counts.released.load(Ordering::SeqCst), 1);
                assert_eq!(pyv8c_waiter_subscribe(waiter, notify, release, pointer), 13);
                assert_eq!(counts.fired.load(Ordering::SeqCst), 1);
                assert_eq!(counts.released.load(Ordering::SeqCst), 2);
                // Notification did not take the result.
                assert_eq!(take(waiter).state, 1);
            }
        }
    }
}

#[test]
fn waiter_subscribe_races_owner_close_without_lost_notification() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Counts {
        fired: AtomicUsize,
        released: AtomicUsize,
    }
    unsafe extern "C" fn notify(data: usize) {
        unsafe { &*(data as *const Counts) }
            .fired
            .fetch_add(1, Ordering::SeqCst);
    }
    unsafe extern "C" fn release(data: usize) {
        unsafe { &*(data as *const Counts) }
            .released
            .fetch_add(1, Ordering::SeqCst);
    }
    for _ in 0..5 {
        let mut fixture = Fixture::new();
        let (_, _, waiter) = fixture.watch(1, 0);
        let counts = Arc::new(Counts {
            fired: AtomicUsize::new(0),
            released: AtomicUsize::new(0),
        });
        let barrier = Arc::new(Barrier::new(2));
        let pointer = waiter as usize;
        let thread_counts = counts.clone();
        let thread_barrier = barrier.clone();
        let thread = thread::spawn(move || {
            thread_barrier.wait();
            assert_eq!(
                unsafe {
                    pyv8c_waiter_subscribe(
                        pointer as *const WaiterHandle,
                        notify,
                        release,
                        Arc::as_ptr(&thread_counts) as usize,
                    )
                },
                0
            );
        });
        barrier.wait();
        assert_eq!(unsafe { pyv8c_runtime_close(fixture.runtime) }, 0);
        thread.join().unwrap();
        assert_eq!(counts.fired.load(Ordering::SeqCst), 1);
        assert_eq!(counts.released.load(Ordering::SeqCst), 1);
    }
}

struct Fixture {
    runtime: *mut Runtime,
    browser: Handle,
    profile: Handle,
    token: DocumentToken,
    endpoints: Vec<DispatchHandles>,
}
impl Fixture {
    fn new() -> Self {
        unsafe {
            let runtime = pyv8c_runtime_create();
            let mut browser = Handle::default();
            let mut profile = Handle::default();
            let mut page = Handle::default();
            let mut token = DocumentToken::default();
            assert_eq!(pyv8c_browser_create(runtime, &mut browser), 0);
            assert_eq!(pyv8c_profile_create(runtime, browser, &mut profile), 0);
            assert_eq!(pyv8c_page_create(runtime, profile, &mut page), 0);
            assert_eq!(pyv8c_page_document(runtime, page, &mut token), 0);
            Self {
                runtime,
                browser,
                profile,
                token,
                endpoints: vec![],
            }
        }
    }
    fn watch(
        &mut self,
        kind: u32,
        deadline: u64,
    ) -> (OperationHandle, *mut OperationPort, *mut WaiterHandle) {
        unsafe {
            let mut handle = OperationHandle::default();
            let opts = OperationOptions {
                target: self.token.page,
                document: self.token,
                deadline_ns: deadline,
                label: b"dispatch".as_ptr(),
                label_len: 8,
                kind,
                flags: DOCUMENT_BOUND,
            };
            assert_eq!(pyv8c_operation_submit(self.runtime, &opts, &mut handle), 0);
            let mut handles = DispatchHandles {
                port: std::ptr::null_mut(),
                waiter: std::ptr::null_mut(),
            };
            assert_eq!(pyv8c_operation_watch(self.runtime, handle, &mut handles), 0);
            let result = (handle, handles.port, handles.waiter);
            self.endpoints.push(handles);
            result
        }
    }
    fn run(&self, timeout: u64) -> u32 {
        unsafe {
            let mut result = 99;
            assert_eq!(pyv8c_runtime_run_one(self.runtime, timeout, &mut result), 0);
            result
        }
    }
    fn stats(&self) -> SchedulerStats {
        unsafe {
            let mut stats = SchedulerStats::default();
            assert_eq!(pyv8c_scheduler_stats(self.runtime, &mut stats), 0);
            stats
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        unsafe {
            if !self.runtime.is_null() {
                assert_eq!(pyv8c_runtime_destroy(self.runtime), 0);
            }
            for handles in &self.endpoints {
                pyv8c_port_destroy(handles.port);
                pyv8c_waiter_destroy(handles.waiter);
            }
        }
    }
}
unsafe fn take(waiter: *mut WaiterHandle) -> OperationInfo {
    unsafe {
        let mut reply = OperationReply::default();
        assert_eq!(pyv8c_waiter_take(waiter, 0, &mut reply), 0);
        let info = reply.info;
        pyv8c_operation_reply_free(&mut reply);
        info
    }
}

#[test]
fn scheduler_layout_validation_and_owner_wait_rules() {
    unsafe {
        assert_eq!(pyv8c_scheduler_abi_version(), 4);
        assert_eq!(
            (size_of::<DispatchHandles>(), align_of::<DispatchHandles>()),
            (16, 8)
        );
        assert_eq!(offset_of!(DispatchHandles, waiter), 8);
        assert_eq!(
            (size_of::<SchedulerStats>(), align_of::<SchedulerStats>()),
            (40, 8)
        );
        assert_eq!(
            [
                offset_of!(SchedulerStats, posted),
                offset_of!(SchedulerStats, delivered),
                offset_of!(SchedulerStats, discarded),
                offset_of!(SchedulerStats, queued),
                offset_of!(SchedulerStats, waiters)
            ],
            [0, 8, 16, 24, 32]
        );
        let mut f = Fixture::new();
        let (operation, port, waiter) = f.watch(1, 0);
        let mut duplicate = DispatchHandles {
            port: std::ptr::null_mut(),
            waiter: std::ptr::null_mut(),
        };
        assert_eq!(
            pyv8c_operation_watch(f.runtime, operation, &mut duplicate),
            ErrorCode::AlreadySettled as i32
        );
        assert!(duplicate.port.is_null());
        assert_eq!(pyv8c_port_finish(port, 0, std::ptr::null(), 1), 1);
        assert_eq!(pyv8c_waiter_take(waiter, 0, std::ptr::null_mut()), 1);
        let mut reply = OperationReply::default();
        reply.info.error = 99;
        assert_eq!(pyv8c_waiter_take(waiter, 1, &mut reply), 1);
        assert_eq!(pyv8c_waiter_take(waiter, 0, &mut reply), 12);
        assert_eq!(reply.info.error, 99);
        assert_eq!(pyv8c_operation_take(f.runtime, operation, &mut reply), 1);
        let address = f.runtime as usize;
        thread::spawn(move || {
            let mut out = 99;
            assert_eq!(
                pyv8c_runtime_run_one(address as *mut Runtime, 0, &mut out),
                3
            );
            assert_eq!(out, 99);
        })
        .join()
        .unwrap();
        assert_eq!(f.run(0), 0);
    }
}

#[test]
fn cross_thread_delivery_snapshots_bytes_and_consumes_once() {
    unsafe {
        let mut f = Fixture::new();
        let (_, port, waiter) = f.watch(2, 0);
        let address = port as usize;
        thread::spawn(move || {
            let mut payload = [1, 0, 255];
            assert_eq!(
                pyv8c_port_finish(
                    address as *mut OperationPort,
                    42,
                    payload.as_ptr(),
                    payload.len()
                ),
                0
            );
            payload.fill(9);
        })
        .join()
        .unwrap();
        assert_eq!(f.stats().queued, 1);
        assert_eq!(f.run(0), 1);
        let mut reply = OperationReply::default();
        assert_eq!(pyv8c_waiter_take(waiter, 0, &mut reply), 0);
        assert_eq!(reply.info.state, OperationState::Failed as u32);
        assert_eq!(reply.info.error, 42);
        assert_eq!(
            std::slice::from_raw_parts(reply.data, reply.data_len),
            &[1, 0, 255]
        );
        pyv8c_operation_reply_free(&mut reply);
        assert_eq!(pyv8c_waiter_take(waiter, 0, &mut reply), 4);
        assert_eq!(pyv8c_port_cancel(port), 13);
        assert_eq!((f.stats().queued, f.stats().waiters), (0, 0));
        let mut stats = OperationStats::default();
        assert_eq!(pyv8c_operation_stats(f.runtime, &mut stats), 0);
        assert_eq!((stats.pending, stats.terminal, stats.consumed), (0, 0, 1));
    }
}

#[test]
fn source_round_robin_and_fifo_prevent_command_flood_starvation() {
    unsafe {
        let mut f = Fixture::new();
        let mut commands = vec![];
        for _ in 0..20 {
            let (_, port, waiter) = f.watch(1, 0);
            commands.push(waiter);
            assert_eq!(pyv8c_port_cancel(port), 0);
        }
        let (_, port, resource) = f.watch(2, 0);
        assert_eq!(pyv8c_port_cancel(port), 0);
        assert_eq!(f.run(0), 1);
        assert_eq!(take(commands[0]).reason, CancelReason::Explicit as u32);
        assert_eq!(f.run(0), 1);
        assert_eq!(take(resource).reason, CancelReason::Explicit as u32);
        for waiter in commands.into_iter().skip(1) {
            assert_eq!(f.run(0), 1);
            take(waiter);
        }
        assert_eq!((f.stats().queued, f.stats().waiters), (0, 0));
    }
}

#[test]
fn lifecycle_invalidation_retires_queued_work_and_preserves_sibling() {
    unsafe {
        let mut f = Fixture::new();
        let (_, port, old) = f.watch(2, 0);
        assert_eq!(pyv8c_port_finish(port, 0, b"stale".as_ptr(), 5), 0);
        let mut next = DocumentToken::default();
        assert_eq!(
            pyv8c_page_replace_document(f.runtime, f.token, &mut next),
            0
        );
        assert_eq!(take(old).reason, CancelReason::DocumentReplaced as u32);
        assert_eq!(f.stats().queued, 0);
        assert_eq!(pyv8c_port_cancel(port), 13);
        f.token = next;
        let (_, _, live) = f.watch(1, 0);
        let mut page = Handle::default();
        let mut sibling_token = DocumentToken::default();
        assert_eq!(pyv8c_page_create(f.runtime, f.profile, &mut page), 0);
        assert_eq!(pyv8c_page_document(f.runtime, page, &mut sibling_token), 0);
        f.token = sibling_token;
        let (_, sibling_port, sibling) = f.watch(2, 0);
        assert_eq!(pyv8c_object_close(f.runtime, next.page), 0);
        assert_eq!(take(live).reason, CancelReason::OwnerClosed as u32);
        let mut reply = OperationReply::default();
        assert_eq!(pyv8c_waiter_take(sibling, 0, &mut reply), 12);
        assert_eq!(pyv8c_port_cancel(sibling_port), 0);
        assert_eq!(f.run(0), 1);
        take(sibling);
        assert_eq!(pyv8c_object_close(f.runtime, f.browser), 0);
    }
}

#[test]
fn finish_cancel_order_and_duplicate_delivery_repeat_five_times() {
    unsafe {
        for _ in 0..5 {
            for cancel_first in [true, false] {
                let mut f = Fixture::new();
                let (_, port, waiter) = f.watch(2, 0);
                if cancel_first {
                    assert_eq!(pyv8c_port_cancel(port), 0);
                }
                assert_eq!(pyv8c_port_finish(port, 0, std::ptr::null(), 0), 0);
                if !cancel_first {
                    assert_eq!(pyv8c_port_cancel(port), 0);
                }
                assert_eq!(f.run(0), 1);
                assert_eq!(take(waiter).state, if cancel_first { 3 } else { 1 });
                assert_eq!(
                    (f.stats().queued, f.stats().waiters, f.stats().discarded),
                    (0, 0, 1)
                );
            }
        }
    }
}

#[test]
fn close_races_posting_and_notifies_blocked_waiter_after_runtime_destruction() {
    unsafe {
        for _ in 0..5 {
            let mut f = Fixture::new();
            let (_, port, waiter) = f.watch(2, 0);
            let barrier = Arc::new(Barrier::new(3));
            let post_barrier = barrier.clone();
            let address = port as usize;
            let producer = thread::spawn(move || {
                post_barrier.wait();
                for _ in 0..128 {
                    let status =
                        pyv8c_port_finish(address as *mut OperationPort, 0, b"late".as_ptr(), 4);
                    assert!(status == 0 || status == 4);
                    if status != 0 {
                        break;
                    }
                }
            });
            let wait_barrier = barrier.clone();
            let address = waiter as usize;
            let consumer = thread::spawn(move || {
                wait_barrier.wait();
                let mut reply = OperationReply::default();
                assert_eq!(
                    pyv8c_waiter_take(address as *mut WaiterHandle, 2_000_000_000, &mut reply),
                    0
                );
                assert_eq!(reply.info.reason, CancelReason::RuntimeClosed as u32);
                pyv8c_operation_reply_free(&mut reply);
            });
            barrier.wait();
            assert_eq!(pyv8c_runtime_close(f.runtime), 0);
            let stats = f.stats();
            assert_eq!((stats.queued, stats.waiters), (0, 0));
            assert_eq!(stats.posted, stats.delivered + stats.discarded);
            assert_eq!(pyv8c_runtime_destroy(f.runtime), 0);
            f.runtime = std::ptr::null_mut();
            producer.join().unwrap();
            consumer.join().unwrap();
            assert_eq!(pyv8c_port_cancel(port), 4);
        }
    }
}

#[test]
fn owner_wait_wakes_on_delivery_and_absolute_deadline() {
    unsafe {
        let mut f = Fixture::new();
        let (_, port, waiter) = f.watch(2, 0);
        let address = port as usize;
        let worker =
            thread::spawn(move || assert_eq!(pyv8c_port_cancel(address as *mut OperationPort), 0));
        assert_eq!(f.run(2_000_000_000), 1);
        worker.join().unwrap();
        take(waiter);
        let mut now = 0;
        assert_eq!(pyv8c_operation_now_ns(f.runtime, &mut now), 0);
        let (_, _, waiter) = f.watch(2, now + 100_000_000);
        // A consumer timeout is just a poll timeout; it does not cancel the operation.
        let address = waiter as usize;
        thread::spawn(move || {
            let mut reply = OperationReply::default();
            assert_eq!(
                pyv8c_waiter_take(address as *mut WaiterHandle, 1, &mut reply),
                12
            );
        })
        .join()
        .unwrap();
        assert_eq!(f.run(2_000_000_000), 2);
        assert_eq!(take(waiter).reason, CancelReason::Deadline as u32);
        let (_, _, waiter) = f.watch(1, 0);
        assert_eq!(pyv8c_runtime_destroy(f.runtime), 0);
        f.runtime = std::ptr::null_mut();
        assert_eq!(take(waiter).reason, CancelReason::RuntimeClosed as u32);
    }
}

#[test]
fn terminal_watch_reports_stale_delivery_and_waiter_has_one_consumer() {
    unsafe {
        let mut f = Fixture::new();
        // A raw completion is not delivery. Watching after replacement must not
        // turn its stale bytes into success or leave a terminal record behind.
        let mut operation = OperationHandle::default();
        let options = OperationOptions {
            target: f.token.page,
            document: f.token,
            deadline_ns: 0,
            label: std::ptr::null(),
            label_len: 0,
            kind: 2,
            flags: DOCUMENT_BOUND,
        };
        assert_eq!(
            pyv8c_operation_submit(f.runtime, &options, &mut operation),
            0
        );
        assert_eq!(
            pyv8c_operation_finish(f.runtime, operation, 0, b"old".as_ptr(), 3),
            0
        );
        let mut next = DocumentToken::default();
        assert_eq!(
            pyv8c_page_replace_document(f.runtime, f.token, &mut next),
            0
        );
        let mut handles = DispatchHandles {
            port: std::ptr::null_mut(),
            waiter: std::ptr::null_mut(),
        };
        assert_eq!(pyv8c_operation_watch(f.runtime, operation, &mut handles), 0);
        let mut reply = OperationReply::default();
        reply.info.error = 123;
        assert_eq!(
            pyv8c_waiter_take(handles.waiter, 0, &mut reply),
            ErrorCode::StaleDocument as i32
        );
        assert_eq!(reply.info.error, 123);
        f.endpoints.push(handles);
        f.token = next;
        let (_, _, waiter) = f.watch(1, 0);
        let barrier = Arc::new(Barrier::new(3));
        let consumers: Vec<_> = (0..2)
            .map(|_| {
                let barrier = barrier.clone();
                let address = waiter as usize;
                thread::spawn(move || {
                    barrier.wait();
                    let mut reply = OperationReply::default();
                    let status =
                        pyv8c_waiter_take(address as *mut WaiterHandle, 2_000_000_000, &mut reply);
                    if status == 0 {
                        assert_eq!(reply.info.reason, CancelReason::RuntimeClosed as u32);
                    }
                    pyv8c_operation_reply_free(&mut reply);
                    status
                })
            })
            .collect();
        barrier.wait();
        assert_eq!(pyv8c_runtime_close(f.runtime), 0);
        let mut statuses: Vec<_> = consumers.into_iter().map(|t| t.join().unwrap()).collect();
        statuses.sort();
        assert_eq!(statuses, [0, ErrorCode::Closed as i32]);
        assert_eq!((f.stats().waiters, f.stats().queued), (0, 0));
    }
}
