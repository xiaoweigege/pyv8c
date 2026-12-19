use super::*;
// Independent of page queues: posting an ordinary task never wakes the watchdog.
// Capture the epoch before scanning live tickets to avoid losing a concurrent cancel.
static INTERRUPT: (Mutex<u64>, Condvar) = (Mutex::new(0), Condvar::new());
pub(crate) fn interrupt_wake() {
    let mut epoch = INTERRUPT.0.lock().unwrap_or_else(|e| e.into_inner());
    *epoch = epoch.wrapping_add(1);
    INTERRUPT.1.notify_all();
}
pub(crate) fn interrupt_wait(observed: u64, ns: u64) -> u64 {
    let guard = INTERRUPT.0.lock().unwrap_or_else(|e| e.into_inner());
    if ns == 0 || *guard != observed {
        return *guard;
    }
    if ns == u64::MAX {
        return *INTERRUPT.1.wait(guard).unwrap_or_else(|e| e.into_inner());
    }
    *INTERRUPT
        .1
        .wait_timeout(guard, Duration::from_nanos(ns))
        .unwrap_or_else(|e| e.into_inner())
        .0
}

// Independent shared data, valid beyond Runtime/Host destruction. A task's
// cancellation flag is unique to its never-reused operation identity.
pub struct ExecutionControl {
    pub inbox: Arc<Inbox>,
    pub cancelled: Option<Arc<AtomicBool>>,
}

impl ExecutionControl {
    pub fn wake(&self) -> Result<()> {
        self.inbox.wake()
    }
    pub fn reason(&self) -> u32 {
        if self.inbox.close_requested() {
            2
        } else if self
            .cancelled
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Acquire))
        {
            1
        } else {
            0
        }
    }
}
