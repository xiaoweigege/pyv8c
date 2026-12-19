//! Ordinary-data ingress and result mailboxes. No V8/Python callback runs here.
mod completion;
mod control;
pub(crate) mod operations;
pub(crate) mod timers;
pub(crate) use completion::{OperationWaiter, Registration};
pub(crate) use control::{ExecutionControl, interrupt_wait, interrupt_wake};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;
use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use self::operations::{OperationHandle, OperationKind, TakenOperation};
use crate::error::ErrorCode;

type Result<T> = std::result::Result<T, ErrorCode>;
static REQUEST_TRACE: OnceLock<bool> = OnceLock::new();
static EVALUATION_TRACE: OnceLock<bool> = OnceLock::new();
pub(crate) fn trace_time() -> Option<SystemTime> {
    REQUEST_TRACE
        .get_or_init(|| std::env::var_os("PYV8C_REQUEST_TRACE").is_some_and(|value| value == "1"))
        .then(SystemTime::now)
}
pub(super) fn evaluation_trace_time() -> Option<SystemTime> {
    EVALUATION_TRACE
        .get_or_init(|| {
            std::env::var_os("PYV8C_EVALUATION_TRACE").is_some_and(|value| value == "1")
        })
        .then(SystemTime::now)
}
fn trace_at(operation: OperationHandle, event: &str, time: Option<SystemTime>) {
    use std::io::Write;
    let Some(time) = time else { return };
    let timestamp = time
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let line = format!(
        "{{\"component\":\"runtime\",\"event\":\"{event}\",\"runtime\":{},\"operation\":{},\"time_unix_ns\":{timestamp}}}\n",
        operation.runtime, operation.id
    );
    let _ = std::io::stderr().lock().write_all(line.as_bytes());
}
pub(crate) fn trace_evaluation(operation: OperationHandle, event: &str) {
    trace_at(operation, event, evaluation_trace_time());
}
type PrepareCommand =
    Box<dyn FnOnce(&crate::Runtime, Result<u64>) -> Option<EvaluationTask> + Send>;
pub struct OwnerCommand {
    pub deadline: u64,
    pub prepare: PrepareCommand,
}
pub enum Delivery {
    Owner(OwnerCommand),
    Finish {
        operation: OperationHandle,
        error: i32,
        data: Vec<u8>,
    },
    Socket(
        OperationHandle,
        Arc<AtomicBool>,
        crate::resources::websocket::Event,
    ),
    Cancel(OperationHandle),
    Evaluate(EvaluationTask),
    Callback(EvaluationTask),
}
impl Delivery {
    fn operation(&self) -> Option<OperationHandle> {
        match self {
            Self::Owner(_) => None,
            Self::Finish { operation, .. }
            | Self::Cancel(operation)
            | Self::Socket(operation, ..) => Some(*operation),
            Self::Evaluate(task) | Self::Callback(task) => Some(task.operation),
        }
    }
}
#[derive(Default)]
struct Queue {
    closed: bool,
    generation: u64,
    sources: [BTreeMap<u64, Delivery>; 3],
    // (operation id, sequence) allows retirement without visiting siblings.
    queued: BTreeSet<(u64, u64)>,
    next_source: usize,
    posted: u64,
    delivered: u64,
    discarded: u64,
}
#[derive(Default)]
pub struct Inbox {
    queue: Mutex<Queue>,
    wake: Condvar,
    close_requested: AtomicBool,
    finalized: AtomicBool,
}
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskRun {
    Idle = 0,
    Executed = 1,
    Deadline = 2,
    CloseRequested = 3,
}
#[repr(C)]
#[derive(Default, Debug)]
pub struct SchedulerStats {
    pub posted: u64,
    pub delivered: u64,
    pub discarded: u64,
    pub queued: u64,
    pub waiters: u64,
}
const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    assert!(size_of::<SchedulerStats>() == 40 && align_of::<SchedulerStats>() == 8);
    assert!(offset_of!(SchedulerStats, posted) == 0 && offset_of!(SchedulerStats, delivered) == 8);
    assert!(
        offset_of!(SchedulerStats, discarded) == 16 && offset_of!(SchedulerStats, queued) == 24
    );
    assert!(offset_of!(SchedulerStats, waiters) == 32);
};
impl Inbox {
    pub fn request_close(&self) -> Result<()> {
        let mut q = self.queue.lock().map_err(|_| ErrorCode::Panic)?;
        if self.finalized.load(Ordering::Acquire) {
            return Err(ErrorCode::Closed);
        }
        self.close_requested.store(true, Ordering::Release);
        interrupt_wake();
        q.closed = true;
        q.generation = q.generation.wrapping_add(1);
        let discarded = std::mem::take(&mut q.sources);
        q.discarded += discarded.iter().map(|s| s.len() as u64).sum::<u64>();
        q.queued.clear();
        drop(q);
        drop(discarded);
        self.wake.notify_all();
        Ok(())
    }
    pub fn close_requested(&self) -> bool {
        self.close_requested.load(Ordering::Acquire)
    }

    pub fn submit(&self, command: OwnerCommand) -> Result<()> {
        self.post(2, &AtomicBool::new(true), Delivery::Owner(command))
    }
    #[cfg(feature = "test-probes")]
    pub fn owner_pending(&self) -> bool {
        self.queue.lock().is_ok_and(|q| !q.sources[2].is_empty())
    }
    fn post(&self, source: usize, active: &AtomicBool, delivery: Delivery) -> Result<()> {
        let mut q = self.queue.lock().map_err(|_| ErrorCode::Panic)?;
        if q.closed {
            return Err(ErrorCode::Closed);
        }
        if !active.load(Ordering::Acquire) {
            return Err(ErrorCode::AlreadySettled);
        }
        let seq = q.posted.checked_add(1).ok_or(ErrorCode::Overflow)?;
        if let Some(op) = delivery.operation() {
            q.queued.insert((op.id, seq));
        }
        q.sources[source].insert(seq, delivery);
        q.posted = seq;
        q.generation = q.generation.wrapping_add(1);
        self.wake.notify_one();
        Ok(())
    }
    pub fn generation(&self) -> Result<u64> {
        self.queue
            .lock()
            .map(|queue| queue.generation)
            .map_err(|_| ErrorCode::Panic)
    }
    pub fn wake(&self) -> Result<()> {
        let mut queue = self.queue.lock().map_err(|_| ErrorCode::Panic)?;
        if queue.closed {
            return Err(ErrorCode::Closed);
        }
        queue.generation = queue.generation.wrapping_add(1);
        self.wake.notify_all();
        Ok(())
    }
    pub fn pop_if_unchanged(
        &self,
        generation: Option<u64>,
        timeout: Duration,
    ) -> Result<Option<Delivery>> {
        let start = Instant::now();
        let mut q = self.queue.lock().map_err(|_| ErrorCode::Panic)?;
        loop {
            if q.closed {
                return Err(ErrorCode::Closed);
            }
            for offset in 0..q.sources.len() {
                let source = (q.next_source + offset) % q.sources.len();
                if let Some((seq, message)) = q.sources[source].pop_first() {
                    if let Some(op) = message.operation() {
                        q.queued.remove(&(op.id, seq));
                    }
                    q.next_source = (source + 1) % q.sources.len();
                    q.delivered += 1;
                    drop(q);
                    if source == 1 && matches!(message, Delivery::Finish { .. }) {
                        trace_at(
                            message.operation().unwrap(),
                            "owner_delivered",
                            trace_time(),
                        );
                    }
                    return Ok(Some(message));
                }
            }
            if generation.is_some_and(|expected| q.generation != expected) {
                return Ok(None);
            }
            let remaining = timeout.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                return Ok(None);
            }
            q = self
                .wake
                .wait_timeout(q, remaining)
                .map_err(|_| ErrorCode::Panic)?
                .0;
        }
    }
    pub fn retire(&self, operation: OperationHandle, active: &AtomicBool) {
        // Use the same lock as post: no task can slip in after terminal cleanup.
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        active.store(false, Ordering::Release);
        while let Some(key @ (_, seq)) = q
            .queued
            .range((operation.id, 0)..=(operation.id, u64::MAX))
            .next()
            .copied()
        {
            q.queued.remove(&key);
            for source in &mut q.sources {
                if source.remove(&seq).is_some() {
                    break;
                }
            }
            q.discarded += 1;
        }
    }
    pub fn close(&self) {
        self.finalized.store(true, Ordering::Release);
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        q.closed = true;
        q.generation = q.generation.wrapping_add(1);
        let discarded = std::mem::take(&mut q.sources);
        q.discarded += discarded.iter().map(|s| s.len() as u64).sum::<u64>();
        q.queued.clear();
        drop(q);
        drop(discarded);
        self.wake.notify_all();
    }
    pub fn stats(&self, waiters: usize) -> SchedulerStats {
        let q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        SchedulerStats {
            posted: q.posted,
            delivered: q.delivered,
            discarded: q.discarded,
            queued: q.sources.iter().map(|s| s.len() as u64).sum(),
            waiters: waiters as u64,
        }
    }
}

#[derive(Clone)]
pub struct OperationPort {
    inbox: Arc<Inbox>,
    active: Arc<AtomicBool>,
    operation: OperationHandle,
    source: usize,
}
impl OperationPort {
    pub fn trace(&self, event: &str) {
        if self.source == 1 {
            trace_at(self.operation, event, trace_time());
        }
    }
    pub fn socket_event(&self, event: crate::resources::websocket::Event) -> Result<()> {
        self.inbox.post(
            self.source,
            &self.active,
            Delivery::Socket(self.operation, self.active.clone(), event),
        )
    }
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }
    pub fn finish(&self, error: i32, data: Vec<u8>) -> Result<()> {
        let posted = trace_time();
        let result = self.inbox.post(
            self.source,
            &self.active,
            Delivery::Finish {
                operation: self.operation,
                error,
                data,
            },
        );
        if result.is_ok() && self.source == 1 {
            trace_at(self.operation, "completion_posted", posted);
        }
        result
    }
    pub fn cancel(&self) -> Result<()> {
        self.inbox
            .post(self.source, &self.active, Delivery::Cancel(self.operation))
    }
}
// One prepared operation, no Host/Context pointer crosses the thread boundary.
pub struct EvaluationTask {
    pub operation: OperationHandle,
    pub realm: u64,
    pub source: String,
    pub kind: EvaluationKind,
    pub cancelled: Arc<AtomicBool>,
    pub inbox: Arc<Inbox>,
}
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvaluationKind {
    Script = 0,
    Callback = 1,
}
pub struct EvaluationPort {
    port: OperationPort,
    realm: u64,
    posted: AtomicBool,
    cancelled: Arc<AtomicBool>,
}
impl EvaluationPort {
    pub fn new(port: OperationPort, realm: u64) -> Self {
        Self {
            port,
            realm,
            posted: AtomicBool::new(false),
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }
    pub fn claim(&self, source: String) -> Result<EvaluationTask> {
        self.claim_as(source, EvaluationKind::Script)
    }
    pub fn claim_callback(&self) -> Result<EvaluationTask> {
        self.claim_as(String::new(), EvaluationKind::Callback)
    }
    fn claim_as(&self, source: String, kind: EvaluationKind) -> Result<EvaluationTask> {
        if self.posted.swap(true, Ordering::AcqRel) {
            return Err(ErrorCode::AlreadySettled);
        }
        Ok(EvaluationTask {
            operation: self.port.operation,
            realm: self.realm,
            source,
            kind,
            cancelled: self.cancelled.clone(),
            inbox: self.port.inbox.clone(),
        })
    }
    pub fn post(&self, source: String) -> Result<()> {
        let task = self.claim(source)?;
        self.post_task(task)
    }
    pub fn post_callback(&self) -> Result<()> {
        let task = self.claim_callback()?;
        self.post_task(task)
    }
    fn post_task(&self, task: EvaluationTask) -> Result<()> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err(ErrorCode::AlreadySettled);
        }
        let operation = task.operation;
        let result = self.port.inbox.post(
            0,
            &self.port.active,
            match task.kind {
                EvaluationKind::Script => Delivery::Evaluate(task),
                EvaluationKind::Callback => Delivery::Callback(task),
            },
        );
        if result.is_ok() {
            trace_evaluation(operation, "evaluation_posted");
        }
        result
    }
    pub fn cancel(&self) -> Result<()> {
        self.cancelled.store(true, Ordering::Release);
        interrupt_wake();
        self.port.cancel()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generation_closes_the_check_before_sleep_race() {
        let inbox = Inbox::default();
        let observed = inbox.generation().unwrap();
        inbox.wake().unwrap();
        let start = Instant::now();
        assert!(
            inbox
                .pop_if_unchanged(Some(observed), Duration::from_secs(5))
                .unwrap()
                .is_none()
        );
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn wake_interrupts_an_idle_scheduler_wait() {
        let inbox = Arc::new(Inbox::default());
        let observed = inbox.generation().unwrap();
        let waiter = inbox.clone();
        let (ready, started) = std::sync::mpsc::channel();
        let task = thread::spawn(move || {
            ready.send(()).unwrap();
            waiter
                .pop_if_unchanged(Some(observed), Duration::from_secs(5))
                .unwrap()
        });
        started.recv().unwrap();
        let start = Instant::now();
        inbox.wake().unwrap();
        assert!(task.join().unwrap().is_none());
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn callback_posts_a_distinct_owner_task_without_script_source() {
        let inbox = Arc::new(Inbox::default());
        let operation = OperationHandle { runtime: 7, id: 9 };
        let active = Arc::new(AtomicBool::new(true));
        let port = OperationPort {
            inbox: inbox.clone(),
            active,
            operation,
            source: 0,
        };
        let callback = EvaluationPort::new(port, 4);
        callback.post_callback().unwrap();
        let task = inbox
            .pop_if_unchanged(None, Duration::ZERO)
            .unwrap()
            .expect("callback task is queued");
        let Delivery::Callback(task) = task else {
            panic!("callback must use the callback task variant");
        };
        assert_eq!(task.kind, EvaluationKind::Callback);
        assert!(task.source.is_empty());
        assert_eq!(task.realm, 4);
        assert_eq!(task.operation, operation);
    }
}
