//! One immutable result per submission. Waiting callers have independent clocks.
use crate::{Error, owner::State};
use std::{
    sync::{Arc, Condvar, Mutex, OnceLock, Weak},
    time::{Duration, Instant},
};

type Notice = Box<dyn FnOnce() + Send>;
pub(crate) struct Slot<T> {
    ready: Condvar,
    listeners: Mutex<Vec<Notice>>,
    // Readers borrow the published value without holding the listener lock.
    result: OnceLock<Result<T, Error>>,
}
impl<T> Slot<T> {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            ready: Condvar::new(),
            listeners: Mutex::new(Vec::new()),
            result: OnceLock::new(),
        })
    }
    /// Call only after claiming the ticket under State and releasing that lock.
    pub(crate) fn complete(&self, result: Result<T, Error>) {
        let listeners = {
            let mut pending = self.listeners.lock().unwrap();
            if self.result.set(result).is_err() {
                return;
            }
            std::mem::take(&mut *pending)
        };
        self.ready.notify_all();
        for listener in listeners {
            notify(listener);
        }
    }
    pub(crate) fn wait(&self, timeout: Option<Duration>) -> Result<&T, Error> {
        if self.result.get().is_none() {
            let start = Instant::now();
            let guard = self.listeners.lock().unwrap();
            let waiting = |_: &mut Vec<Notice>| self.result.get().is_none();
            match timeout {
                Some(duration) => drop(
                    self.ready
                        .wait_timeout_while(
                            guard,
                            duration.saturating_sub(start.elapsed()),
                            waiting,
                        )
                        .unwrap(),
                ),
                None => drop(self.ready.wait_while(guard, waiting).unwrap()),
            }
        }
        self.result
            .get()
            .ok_or(Error::Timeout)?
            .as_ref()
            .map_err(Clone::clone)
    }
}

fn notify(listener: Notice) {
    // A client notification must never unwind the owner or the shared clock.
    let _ = crate::overrides::callback(listener);
}

// Operation identities cannot be mixed with document generations or resource tickets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct OperationId(pub(crate) u64);

pub struct Operation<T = String> {
    pub(crate) id: OperationId,
    pub(crate) state: Weak<Mutex<State>>,
    pub(crate) slot: Arc<Slot<T>>,
}
impl<T> Operation<T> {
    /// Opaque submission identity, local to this owner.
    pub fn id(&self) -> u64 {
        self.id.0
    }
    pub fn is_ready(&self) -> bool {
        self.slot.result.get().is_some()
    }
    pub fn cancel(&self) {
        self.abort(Error::Closed);
    }
    pub(crate) fn abort(&self, error: Error) {
        if let Some(state) = self.state.upgrade() {
            State::abort(&state, self.id, error);
        }
    }
    /// The listener must only schedule work, never block or enter the engine.
    pub fn subscribe(&self, listener: impl FnOnce() + Send + 'static) {
        let mut pending = self.slot.listeners.lock().unwrap();
        if self.is_ready() {
            drop(pending);
            notify(Box::new(listener));
        } else {
            pending.push(Box::new(listener));
        }
    }
    /// Each waiter owns its timeout. A completed value stays valid for the
    /// lifetime of this operation, even after the owner has closed.
    pub fn result_ref(&self, timeout: Option<Duration>) -> Result<&T, Error> {
        if crate::in_callback() {
            return Err(Error::Failed("Cannot wait from an owner callback".into()));
        }
        self.slot.wait(timeout)
    }
}
