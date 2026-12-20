use super::*;
enum Mailbox {
    Pending,
    Ready(Result<TakenOperation>),
    Consumed,
}
pub struct OperationWaiter {
    owner: ThreadId,
    value: Mutex<Mailbox>,
    wake: Condvar,
    notification: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    subscribed: AtomicBool,
}
impl OperationWaiter {
    fn new() -> Self {
        Self {
            owner: thread::current().id(),
            value: Mutex::new(Mailbox::Pending),
            wake: Condvar::new(),
            notification: Mutex::new(None),
            subscribed: AtomicBool::new(false),
        }
    }
    fn complete(&self, operation: OperationHandle, result: Result<TakenOperation>) {
        let mut state = self.value.lock().unwrap_or_else(|e| e.into_inner());
        debug_assert!(matches!(*state, Mailbox::Pending));
        let completed = match &result {
            Ok(value) if value.info.kind == OperationKind::Resource as u32 => trace_time(),
            Ok(value) if value.info.kind == OperationKind::Embedder as u32 => {
                evaluation_trace_time()
            }
            _ => None,
        };
        *state = Mailbox::Ready(result);
        self.wake.notify_all();
        let notification = self
            .notification
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        drop(state);
        trace_at(operation, "waiter_completed", completed);
        if let Some(notify) = notification {
            notify();
        }
    }
    /// One ordinary-data notification, with complete-before-register handled
    /// under the same mailbox lock. The notifier never consumes the result.
    pub fn subscribe(&self, notify: Box<dyn FnOnce() + Send>) -> Result<()> {
        if self.subscribed.swap(true, Ordering::AcqRel) {
            return Err(ErrorCode::AlreadySettled);
        }
        let state = self.value.lock().map_err(|_| ErrorCode::Panic)?;
        let mut slot = self.notification.lock().map_err(|_| ErrorCode::Panic)?;
        if slot.is_some() {
            return Err(ErrorCode::AlreadySettled);
        }
        if matches!(*state, Mailbox::Pending) {
            *slot = Some(notify);
            return Ok(());
        }
        drop(slot);
        drop(state);
        notify();
        Ok(())
    }
    pub fn take(&self, timeout: Duration) -> Result<TakenOperation> {
        let start = Instant::now();
        let mut state = self.value.lock().map_err(|_| ErrorCode::Panic)?;
        while matches!(*state, Mailbox::Pending) {
            if !timeout.is_zero() && thread::current().id() == self.owner {
                return Err(ErrorCode::InvalidArgument);
            }
            let remaining = timeout.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                return Err(ErrorCode::Pending);
            }
            state = self
                .wake
                .wait_timeout(state, remaining)
                .map_err(|_| ErrorCode::Panic)?
                .0;
        }
        match std::mem::replace(&mut *state, Mailbox::Consumed) {
            Mailbox::Ready(result) => result,
            Mailbox::Consumed => Err(ErrorCode::Closed),
            Mailbox::Pending => unreachable!(),
        }
    }
}
pub struct Registration {
    pub(crate) deliver_on_owner: bool,
    pub operation: OperationHandle,
    pub waiter: Arc<OperationWaiter>,
    active: Arc<AtomicBool>,
}
impl Registration {
    pub fn new(
        inbox: Arc<Inbox>,
        operation: OperationHandle,
        kind: OperationKind,
    ) -> (Self, OperationPort) {
        let active = Arc::new(AtomicBool::new(true));
        let port = OperationPort {
            inbox,
            active: active.clone(),
            operation,
            source: match kind {
                OperationKind::Embedder => 0,
                OperationKind::Resource => 1,
            },
        };
        (
            Self {
                operation,
                deliver_on_owner: false,
                waiter: Arc::new(OperationWaiter::new()),
                active,
            },
            port,
        )
    }
    pub fn complete(self, inbox: &Inbox, result: Result<TakenOperation>) {
        inbox.retire(self.operation, &self.active);
        self.waiter.complete(self.operation, result);
    }
}
