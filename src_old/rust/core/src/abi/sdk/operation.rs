//! One setup producer. Dropping a queued command releases waiters even on shutdown.
use super::*;
use crate::scheduler::{
    EvaluationPort, OperationPort, OperationWaiter,
    operations::{CancelReason, OperationHandle, OperationState},
};
use std::{
    collections::VecDeque,
    sync::{
        Condvar,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
#[derive(Default)]
struct Queue {
    keys: Mutex<Option<VecDeque<u64>>>,
    wake: Condvar,
}
#[derive(Clone)]
struct Token(Arc<Queue>, u64);
impl Token {
    fn notify(self) {
        if let Some(keys) = self.0.keys.lock().unwrap().as_mut() {
            keys.push_back(self.1);
            self.0.wake.notify_one()
        }
    }
    fn bind(self, t: &Ticket) -> Result<(), i32> {
        t.waiter
            .subscribe(Box::new(move || self.notify()))
            .map_err(code)
    }
}
pub(super) enum Port {
    Script(EvaluationPort),
    Data(OperationPort),
}
pub(super) struct Ticket {
    pub id: OperationHandle,
    pub waiter: Arc<OperationWaiter>,
    pub port: Port,
}
impl Ticket {
    fn cancel(&self) -> Result<(), i32> {
        match &self.port {
            Port::Script(p) => p.cancel(),
            Port::Data(p) => p.cancel(),
        }
        .map_err(code)
    }
}
#[derive(Default)]
struct Setup {
    started: bool,
    cancelled: bool,
    subscribed: bool,
    waiting: bool,
    token: Option<Token>,
    ready: Option<Result<Ticket, i32>>,
}
#[derive(Default)]
pub(super) struct Pending {
    state: Mutex<Setup>,
    wake: Condvar,
    trace: u64,
}
pub(super) struct Producer(pub Arc<Pending>);
impl Drop for Producer {
    fn drop(&mut self) {
        self.0.finish(Err(CLOSED))
    }
}
impl Pending {
    pub fn new(trace: bool) -> Arc<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Arc::new(Self {
            trace: if trace {
                NEXT.fetch_add(1, Ordering::Relaxed)
            } else {
                0
            },
            ..Default::default()
        })
    }
    pub fn trace(&self, event: &str, id: OperationHandle, status: i32) {
        if self.trace == 0 {
            return;
        }
        use std::io::Write;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let _ = writeln!(
            std::io::stderr().lock(),
            r#"{{"component":"host","event":"{event}","ticket":{},"runtime":{},"operation":{},"status":{status},"time_unix_ns":{now}}}"#,
            self.trace,
            id.runtime,
            id.id
        );
    }
    pub fn begin(&self) -> bool {
        let mut s = self.state.lock().unwrap();
        if s.ready.is_some() {
            return false;
        }
        s.started = true;
        true
    }
    fn publish(&self, s: &mut Setup, mut result: Result<Ticket, i32>) {
        if let Some(token) = s.token.take() {
            match &result {
                Ok(t) => {
                    if let Err(e) = token.clone().bind(t) {
                        token.notify();
                        result = Err(e)
                    }
                }
                Err(_) => token.notify(),
            }
        }
        if let Err(e) = &result {
            self.trace("setup_failed", Default::default(), *e)
        }
        s.ready = Some(result);
        self.wake.notify_all();
    }
    pub fn finish(&self, mut result: Result<Ticket, i32>) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.ready.is_some() {
            return;
        }
        if s.cancelled
            && let Ok(t) = &result
            && let Err(e) = t.cancel()
            && e != CLOSED
            && e != code(ErrorCode::AlreadySettled)
        {
            result = Err(e)
        }
        self.publish(&mut s, result)
    }
    fn cancel(&self) -> Result<(), i32> {
        let mut s = self.state.lock().unwrap();
        if s.cancelled {
            return Ok(());
        }
        if let Some(Ok(t)) = &s.ready {
            t.cancel()?
        } else if !s.started && s.ready.is_none() {
            self.publish(&mut s, Err(CLOSED))
        }
        s.cancelled = true;
        Ok(())
    }
    fn subscribe(&self, q: &Arc<Queue>, key: u64) -> Result<(), i32> {
        let mut s = self.state.lock().unwrap();
        if s.subscribed {
            return Err(code(ErrorCode::AlreadySettled));
        }
        if q.keys.lock().unwrap().is_none() {
            return Err(CLOSED);
        }
        let token = Token(q.clone(), key);
        match &s.ready {
            Some(Ok(t)) => token.bind(t)?,
            Some(Err(_)) => token.notify(),
            None => s.token = Some(token),
        }
        s.subscribed = true;
        Ok(())
    }
    fn wait(&self, timeout: Duration) -> Result<Reply, i32> {
        let start = Instant::now();
        let remaining = || timeout.saturating_sub(start.elapsed());
        let mut s = self.state.lock().unwrap();
        if !s.waiting {
            s.waiting = true;
            self.trace("wait_started", Default::default(), 0)
        }
        let (s, _) = self
            .wake
            .wait_timeout_while(s, remaining(), |s| s.ready.is_none())
            .unwrap();
        let t = s
            .ready
            .as_ref()
            .ok_or(code(ErrorCode::Pending))?
            .as_ref()
            .map_err(|e| *e)?;
        let waiter = t.waiter.clone();
        let id = t.id;
        drop(s);
        let result = waiter.take(remaining()).map_err(|e| {
            if e != ErrorCode::Pending {
                self.trace("result_returned", id, code(e))
            }
            code(e)
        })?;
        let info = result.info;
        let mut error = info.error;
        if error == 0 && info.state == OperationState::Cancelled as u32 {
            error = if info.reason == CancelReason::Deadline as u32 {
                code(ErrorCode::TimedOut)
            } else {
                CLOSED
            }
        }
        self.trace("result_returned", id, error);
        Ok(Reply::new(error, id.id, result.data))
    }
}
#[unsafe(no_mangle)]
extern "C" fn nr_operation_wait(op: Option<&Pending>, ns: u64, out: Option<&mut Reply>) -> i32 {
    call(|| {
        let out = out.ok_or(INVALID)?;
        *out = op.ok_or(INVALID)?.wait(Duration::from_nanos(ns))?;
        Ok(())
    })
}
#[unsafe(no_mangle)]
extern "C" fn nr_operation_cancel(op: Option<&Pending>) -> i32 {
    call(|| op.ok_or(INVALID)?.cancel())
}
#[unsafe(no_mangle)]
extern "C" fn nr_operation_trace_timeout(op: Option<&Pending>) {
    if let Some(p) = op {
        p.trace("wait_timeout", Default::default(), 0)
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn nr_operation_destroy(op: *const Pending) {
    if !op.is_null() {
        unsafe { drop(Arc::from_raw(op)) }
    }
}
#[unsafe(no_mangle)]
extern "C" fn nr_operation_subscribe(
    op: Option<&Pending>,
    queue: Option<&Arc<Queue>>,
    key: u64,
) -> i32 {
    call(|| op.ok_or(INVALID)?.subscribe(queue.ok_or(INVALID)?, key))
}
#[unsafe(no_mangle)]
extern "C" fn nr_completion_create(out: Option<&mut *mut Arc<Queue>>) -> i32 {
    call(|| {
        *out.ok_or(INVALID)? = Box::into_raw(Box::new(Arc::new(Queue {
            keys: Mutex::new(Some(VecDeque::new())),
            wake: Condvar::new(),
        })));
        Ok(())
    })
}
#[unsafe(no_mangle)]
extern "C" fn nr_completion_wait(q: Option<&Arc<Queue>>, key: Option<&mut u64>) -> i32 {
    call(|| {
        let q = q.ok_or(INVALID)?;
        let key = key.ok_or(INVALID)?;
        let mut state = q.keys.lock().unwrap();
        loop {
            if let Some(k) = state.as_mut().ok_or(CLOSED)?.pop_front() {
                *key = k;
                return Ok(());
            }
            state = q.wake.wait(state).unwrap()
        }
    })
}
#[unsafe(no_mangle)]
extern "C" fn nr_completion_close(q: Option<&Arc<Queue>>) {
    if let Some(q) = q {
        q.keys.lock().unwrap_or_else(|e| e.into_inner()).take();
        q.wake.notify_all()
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn nr_completion_destroy(q: *mut Arc<Queue>) {
    if !q.is_null() {
        unsafe { drop(Box::from_raw(q)) }
    }
}

#[cfg(feature = "test-probes")]
#[unsafe(no_mangle)]
extern "C" fn pyv8c_test_queue_idle(q: &Arc<Queue>) -> bool {
    Arc::strong_count(q) == 1
        && q.keys
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(VecDeque::is_empty)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejected_subscription_releases_the_queue_and_wakes_deferred_reader() {
        let queue = Arc::new(Queue {
            keys: Mutex::new(Some(VecDeque::new())),
            wake: Condvar::new(),
        });
        let (reg, port) = crate::scheduler::Registration::new(
            Arc::default(),
            Default::default(),
            crate::scheduler::operations::OperationKind::Embedder,
        );
        reg.waiter.subscribe(Box::new(|| {})).unwrap();
        let ticket = || Ticket {
            id: Default::default(),
            port: Port::Data(port.clone()),
            waiter: reg.waiter.clone(),
        };
        let deferred = Pending::new(false);
        deferred.subscribe(&queue, 7).unwrap();
        deferred.finish(Ok(ticket()));
        assert_eq!(
            queue.keys.lock().unwrap().as_mut().unwrap().pop_front(),
            Some(7)
        );
        assert_eq!(
            deferred.wait(Duration::ZERO).err(),
            Some(code(ErrorCode::AlreadySettled))
        );
        let immediate = Pending::new(false);
        immediate.finish(Ok(ticket()));
        assert_eq!(
            immediate.subscribe(&queue, 8),
            Err(code(ErrorCode::AlreadySettled))
        );
        assert_eq!(Arc::strong_count(&queue), 1);
        assert!(queue.keys.lock().unwrap().as_ref().unwrap().is_empty());
        nr_completion_close(Some(&queue));
        assert_eq!(immediate.subscribe(&queue, 9), Err(CLOSED));
        let q = Arc::new(Queue {
            keys: Mutex::new(Some(VecDeque::new())),
            wake: Condvar::new(),
        });
        let weak = Arc::downgrade(&q);
        let lease = Producer(Pending::new(false));
        lease.0.subscribe(&q, 4).unwrap();
        nr_completion_close(Some(&q));
        drop(q);
        assert!(weak.upgrade().is_some());
        drop(lease);
        assert!(weak.upgrade().is_none());
    }
}
