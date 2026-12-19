use super::*;
use crate::{
    Runtime,
    runtime::{
        ResourceLoad,
        lifecycle::{DocumentToken, Handle},
    },
    scheduler::operations::{CancelReason, OperationKind, OperationState, Submission},
};
use std::{
    sync::{Barrier, Mutex},
    thread,
    time::Duration,
};

#[derive(Clone, Copy, Default)]
enum Mode {
    #[default]
    Pending,
    Inline,
    Fail,
    PartialFailure,
    Panic,
    Empty,
}
#[derive(Default)]
struct Control {
    next: u64,
    pending: HashMap<u64, (ResourceRequest, OperationPort)>,
    mode: Mode,
    cancel_count: u64,
    release_count: u64,
    close_count: u64,
    cancel_error: i32,
    release_error: i32,
    close_error: i32,
    reenter: usize,
    reenter_status: i32,
    reenter_destroy: bool,
    destroy_status: i32,
}
struct Fake(Arc<Mutex<Control>>);
struct FakeJob {
    id: u64,
    control: Arc<Mutex<Control>>,
}
impl ResourceProvider for Fake {
    fn start(&self, request: ResourceRequest, port: &OperationPort) -> StartResult {
        let mut c = self.0.lock().unwrap();
        if c.reenter != 0 {
            // Reentry is rejected before locking Runtime, rather than deadlocking.
            c.reenter_status = unsafe { &*(c.reenter as *const Runtime) }.access(false, |_| 0);
            if c.reenter_destroy {
                c.destroy_status = unsafe {
                    crate::abi::runtime::pyv8c_runtime_destroy(c.reenter as *mut Runtime)
                };
            }
        }
        let mode = c.mode;
        if matches!(mode, Mode::Panic) {
            drop(c);
            panic!("fake provider startup panic");
        }
        if matches!(mode, Mode::Fail) {
            return StartResult {
                error: 71,
                job: None,
            };
        }
        if matches!(mode, Mode::Empty) {
            return StartResult {
                error: 0,
                job: None,
            };
        }
        c.next += 1;
        let id = c.next;
        c.pending.insert(id, (request, port.clone()));
        drop(c);
        if matches!(mode, Mode::Inline | Mode::PartialFailure) {
            port.finish(0, b"inline".to_vec()).unwrap();
        }
        StartResult {
            error: if matches!(mode, Mode::PartialFailure) {
                72
            } else {
                0
            },
            job: Some(Box::new(FakeJob {
                id,
                control: self.0.clone(),
            })),
        }
    }
    fn close(&self) -> Result<(), i32> {
        let mut c = self.0.lock().unwrap();
        c.close_count += 1;
        if c.close_error == 0 {
            Ok(())
        } else {
            Err(c.close_error)
        }
    }
}
impl ResourceJob for FakeJob {
    fn cancel(&mut self) -> Result<(), i32> {
        let mut c = self.control.lock().unwrap();
        c.cancel_count += 1;
        if c.cancel_error == 0 {
            Ok(())
        } else {
            Err(c.cancel_error)
        }
    }
    fn release(self: Box<Self>) -> Result<(), i32> {
        let mut c = self.control.lock().unwrap();
        c.release_count += 1;
        c.pending.remove(&self.id);
        if c.release_error == 0 {
            Ok(())
        } else {
            Err(c.release_error)
        }
    }
}
struct Fixture {
    runtime: Runtime,
    browser: Handle,
    token: DocumentToken,
    control: Arc<Mutex<Control>>,
}
impl Fixture {
    fn new(mode: Mode) -> Self {
        let runtime = Runtime::new();
        let mut browser = Handle::default();
        let mut token = DocumentToken::default();
        let control = Arc::new(Mutex::new(Control {
            mode,
            ..Control::default()
        }));
        assert_eq!(
            runtime.access(false, |s| {
                browser = s.create_browser().unwrap();
                let profile = s.create_profile(browser).unwrap();
                let page = s.create_page(profile).unwrap();
                token = s.lifecycle().current_document(page).unwrap();
                s.install_provider(Arc::new(Fake(control.clone()))).unwrap();
                0
            }),
            0
        );
        Self {
            runtime,
            browser,
            token,
            control,
        }
    }
    fn start(&self, deadline: u64) -> ResourceLoad {
        self.runtime
            .start_resource(
                Submission {
                    target: self.token.page,
                    document: Some(self.token),
                    deadline_ns: deadline,
                    kind: OperationKind::Resource,
                    label: "fixture".into(),
                },
                ResourceRequest {
                    policy: Default::default(),
                    url: "fixture:body".into(),
                    method: "POST".into(),
                    headers: vec![("X-Test".into(), "one".into())],
                    body: vec![1, 0, 255],
                },
                None,
            )
            .unwrap()
    }
    fn stats(&self) -> ResourceStats {
        let mut stats = ResourceStats::default();
        assert_eq!(
            self.runtime.access(true, |s| {
                stats = s.resource_stats();
                0
            }),
            0
        );
        stats
    }
    fn assert_empty(&self) {
        assert_eq!(
            self.runtime.access(true, |s| {
                let ops = s.operation_stats();
                let queue = s.scheduler_stats();
                assert_eq!(
                    (
                        ops.pending,
                        ops.terminal,
                        queue.queued,
                        queue.waiters,
                        s.resource_stats().active
                    ),
                    (0, 0, 0, 0, 0)
                );
                0
            }),
            0
        );
        assert!(self.control.lock().unwrap().pending.is_empty());
    }
}
#[test]
fn inline_result_is_asynchronous_and_request_is_an_owned_snapshot() {
    let f = Fixture::new(Mode::Inline);
    let load = f.start(0);
    assert!(matches!(
        load.waiter.take(Duration::ZERO),
        Err(ErrorCode::Pending)
    ));
    {
        let c = f.control.lock().unwrap();
        let request = &c.pending[&1].0;
        assert_eq!(
            (&*request.url, &*request.method, &request.body),
            ("fixture:body", "POST", &vec![1, 0, 255])
        );
        assert_eq!(request.headers, [("X-Test".into(), "one".into())]);
    }
    assert_eq!(
        f.runtime.run_one(Duration::ZERO).unwrap(),
        crate::scheduler::TaskRun::Executed
    );
    assert_eq!(load.waiter.take(Duration::ZERO).unwrap().data, b"inline");
    assert_eq!((f.stats().completed, f.stats().cancelled), (1, 0));
    f.assert_empty();
}
#[test]
fn fake_provider_controls_reverse_failure_and_duplicate_results() {
    let f = Fixture::new(Mode::Pending);
    let first = f.start(0);
    let second = f.start(0);
    let ports: Vec<_> = f
        .control
        .lock()
        .unwrap()
        .pending
        .values()
        .map(|(_, p)| p.clone())
        .collect();
    thread::spawn(move || {
        for p in ports {
            assert!(p.is_active());
        }
    })
    .join()
    .unwrap();
    second
        .port
        .finish(51, b"transport failure".to_vec())
        .unwrap();
    second.port.finish(0, b"duplicate".to_vec()).unwrap();
    f.runtime.run_one(Duration::ZERO).unwrap();
    let reply = second.waiter.take(Duration::ZERO).unwrap();
    assert_eq!(reply.info.error, 51);
    assert_eq!(reply.data, b"transport failure");
    assert!(matches!(
        first.waiter.take(Duration::ZERO),
        Err(ErrorCode::Pending)
    ));
    first.port.finish(0, b"first".to_vec()).unwrap();
    f.runtime.run_one(Duration::ZERO).unwrap();
    assert_eq!(first.waiter.take(Duration::ZERO).unwrap().data, b"first");
    f.assert_empty();
}
#[test]
fn startup_errors_panic_and_partial_jobs_have_no_success_or_leak() {
    for mode in [Mode::Fail, Mode::PartialFailure, Mode::Panic, Mode::Empty] {
        let f = Fixture::new(mode);
        let load = f.start(0);
        let reply = load.waiter.take(Duration::ZERO).unwrap();
        assert_eq!(reply.info.state, OperationState::Failed as u32);
        assert_eq!(
            reply.info.error,
            match mode {
                Mode::Fail => 71,
                Mode::PartialFailure => 72,
                Mode::Empty => 1,
                _ => 255,
            }
        );
        assert!(reply.data.is_empty());
        assert_eq!(f.stats().start_failures, 1);
        f.assert_empty();
        let c = f.control.lock().unwrap();
        assert_eq!(
            (c.cancel_count, c.release_count),
            if matches!(mode, Mode::PartialFailure) {
                (1, 1)
            } else {
                (0, 0)
            }
        );
    }
}
#[test]
fn navigation_parent_close_and_deadline_cancel_the_external_job() {
    for _ in 0..5 {
        let f = Fixture::new(Mode::Pending);
        let load = f.start(0);
        assert_eq!(
            f.runtime.access(false, |s| {
                s.replace_document(f.token).unwrap();
                0
            }),
            0
        );
        assert_eq!(
            load.waiter.take(Duration::ZERO).unwrap().info.reason,
            CancelReason::DocumentReplaced as u32
        );
        assert_eq!(load.port.finish(0, vec![]), Err(ErrorCode::AlreadySettled));
        assert_eq!(
            (f.stats().cancelled, f.control.lock().unwrap().release_count),
            (1, 1)
        );
        f.assert_empty();
    }
    let f = Fixture::new(Mode::Pending);
    let load = f.start(0);
    assert_eq!(
        f.runtime.access(false, |s| {
            s.close_object(f.browser).unwrap();
            0
        }),
        0
    );
    assert_eq!(
        load.waiter.take(Duration::ZERO).unwrap().info.reason,
        CancelReason::OwnerClosed as u32
    );
    f.assert_empty();
    let f = Fixture::new(Mode::Pending);
    let mut now = 0;
    f.runtime.access(false, |s| {
        now = s.operation_now_ns();
        0
    });
    let load = f.start(now + 100_000_000);
    f.runtime.run_one(Duration::from_secs(2)).unwrap();
    assert_eq!(
        load.waiter.take(Duration::ZERO).unwrap().info.reason,
        CancelReason::Deadline as u32
    );
    assert_eq!(f.stats().cancelled, 1);
    f.assert_empty();
}
#[test]
fn close_races_external_completion_and_late_ports_remain_safe() {
    for _ in 0..5 {
        let f = Fixture::new(Mode::Pending);
        let load = f.start(0);
        let port = load.port.clone();
        let barrier = Arc::new(Barrier::new(2));
        let bg = barrier.clone();
        let worker = thread::spawn(move || {
            bg.wait();
            let result = port.finish(0, b"late".to_vec());
            assert!(result.is_ok() || result == Err(ErrorCode::Closed));
        });
        barrier.wait();
        assert_eq!(f.runtime.shutdown(), 0);
        worker.join().unwrap();
        assert_eq!(
            load.waiter.take(Duration::ZERO).unwrap().info.reason,
            CancelReason::RuntimeClosed as u32
        );
        f.assert_empty();
        let c = f.control.lock().unwrap();
        assert_eq!((c.cancel_count, c.release_count, c.close_count), (1, 1, 1));
        drop(c);
        drop(f);
        assert_eq!(load.port.finish(0, vec![]), Err(ErrorCode::Closed));
    }
}
#[test]
fn cleanup_failures_are_reported_and_all_jobs_and_waiters_are_released() {
    let f = Fixture::new(Mode::Pending);
    let first = f.start(0);
    let second = f.start(0);
    {
        let mut c = f.control.lock().unwrap();
        c.cancel_error = 81;
        c.release_error = 82;
        c.close_error = 83;
    }
    assert_eq!(f.runtime.shutdown(), ErrorCode::ProviderFailure as i32);
    for load in [first, second] {
        assert_eq!(
            load.waiter.take(Duration::ZERO).unwrap().info.reason,
            CancelReason::RuntimeClosed as u32
        );
    }
    assert_eq!((f.stats().cleanup_failures, f.stats().last_error), (5, 83));
    f.assert_empty();
    assert_eq!(f.runtime.shutdown(), ErrorCode::ProviderFailure as i32);
    let c = f.control.lock().unwrap();
    assert_eq!((c.cancel_count, c.release_count, c.close_count), (2, 2, 1));
}
#[test]
fn provider_callbacks_reject_runtime_reentry_without_deadlock() {
    let f = Fixture::new(Mode::Inline);
    f.control.lock().unwrap().reenter = &f.runtime as *const Runtime as usize;
    let load = f.start(0);
    assert_eq!(
        f.control.lock().unwrap().reenter_status,
        ErrorCode::InvalidArgument as i32
    );
    f.runtime.run_one(Duration::ZERO).unwrap();
    load.waiter.take(Duration::ZERO).unwrap();
    f.assert_empty();
}

#[test]
fn rejected_requests_never_start_external_work() {
    let f = Fixture::new(Mode::Pending);
    let missing = Runtime::new();
    let input = || Submission {
        target: f.token.page,
        document: Some(f.token),
        deadline_ns: 0,
        kind: OperationKind::Resource,
        label: String::new(),
    };
    let request = || ResourceRequest {
        policy: Default::default(),
        url: "fixture:body".into(),
        method: "GET".into(),
        headers: vec![],
        body: vec![],
    };
    assert!(matches!(
        missing.start_resource(input(), request(), None),
        Err(10)
    ));
    assert_eq!(
        f.runtime.access(false, |s| {
            s.replace_document(f.token).unwrap();
            0
        }),
        0
    );
    assert!(matches!(
        f.runtime.start_resource(input(), request(), None),
        Err(11)
    ));
    assert_eq!(f.control.lock().unwrap().next, 0);
    assert_eq!(f.stats().started, 0);
    f.assert_empty();
}

#[test]
fn release_failure_is_visible_without_replacing_business_result_or_poisoning_next_task() {
    let f = Fixture::new(Mode::Inline);
    f.control.lock().unwrap().release_error = 84;
    let first = f.start(0);
    assert_eq!(
        f.runtime.run_one(Duration::ZERO),
        Err(ErrorCode::ProviderFailure)
    );
    assert_eq!(first.waiter.take(Duration::ZERO).unwrap().data, b"inline");
    assert_eq!((f.stats().cleanup_failures, f.stats().last_error), (1, 84));
    f.control.lock().unwrap().release_error = 0;
    let second = f.start(0);
    f.runtime.run_one(Duration::ZERO).unwrap();
    assert_eq!(second.waiter.take(Duration::ZERO).unwrap().data, b"inline");
    f.assert_empty();
    assert_eq!(f.runtime.shutdown(), ErrorCode::ProviderFailure as i32);
}

#[test]
fn direct_destroy_reports_cleanup_failure_and_still_releases_all_owned_state() {
    use crate::abi::runtime::{pyv8c_runtime_create, pyv8c_runtime_destroy};
    unsafe {
        let pointer = pyv8c_runtime_create();
        let runtime = &*pointer;
        let control = Arc::new(Mutex::new(Control {
            close_error: 85,
            reenter: pointer as usize,
            reenter_destroy: true,
            ..Control::default()
        }));
        let mut token = DocumentToken::default();
        runtime.access(false, |s| {
            let browser = s.create_browser().unwrap();
            let profile = s.create_profile(browser).unwrap();
            let page = s.create_page(profile).unwrap();
            token = s.lifecycle().current_document(page).unwrap();
            s.install_provider(Arc::new(Fake(control.clone()))).unwrap();
            0
        });
        let load = runtime
            .start_resource(
                Submission {
                    target: token.page,
                    document: Some(token),
                    deadline_ns: 0,
                    kind: OperationKind::Resource,
                    label: String::new(),
                },
                ResourceRequest {
                    policy: Default::default(),
                    url: "fixture:body".into(),
                    method: "GET".into(),
                    headers: vec![],
                    body: vec![],
                },
                None,
            )
            .unwrap();
        // ProviderFailure is a completed destruction with failed external cleanup;
        // it must not be retried with the freed pointer.
        assert_eq!(
            control.lock().unwrap().destroy_status,
            ErrorCode::InvalidArgument as i32
        );
        assert_eq!(
            pyv8c_runtime_destroy(pointer),
            ErrorCode::ProviderFailure as i32
        );
        assert_eq!(
            load.waiter.take(Duration::ZERO).unwrap().info.reason,
            CancelReason::RuntimeClosed as u32
        );
        assert_eq!(load.port.cancel(), Err(ErrorCode::Closed));
        let c = control.lock().unwrap();
        assert!(c.pending.is_empty());
        assert_eq!((c.cancel_count, c.release_count, c.close_count), (1, 1, 1));
    }
}

#[test]
fn close_request_releases_external_jobs_but_keeps_provider_until_final_shutdown() {
    let f = Fixture::new(Mode::Pending);
    let load = f.start(0);
    let mut inbox = None;
    f.runtime.access(false, |state| {
        inbox = Some(state.inbox());
        0
    });
    let inbox = inbox.unwrap();
    thread::spawn(move || inbox.request_close().unwrap())
        .join()
        .unwrap();
    assert_eq!(
        f.runtime.run_one(Duration::ZERO).unwrap(),
        crate::scheduler::TaskRun::CloseRequested
    );
    assert_eq!(
        load.waiter.take(Duration::ZERO).unwrap().info.reason,
        CancelReason::RuntimeClosed as u32
    );
    f.assert_empty();
    {
        let c = f.control.lock().unwrap();
        assert_eq!((c.cancel_count, c.release_count, c.close_count), (1, 1, 0));
    }
    assert_eq!(f.runtime.shutdown(), 0);
    assert_eq!(f.control.lock().unwrap().close_count, 1);
}
