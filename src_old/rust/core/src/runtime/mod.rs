//! Runtime owner and access gate. C exports live in abi/runtime.rs.
use crate::error::ErrorCode;
use std::cell::Cell;
use std::sync::{Arc, Mutex};
use std::thread::{self, ThreadId};
pub(crate) mod agents;
mod dispatch;
pub(crate) mod documents;
mod events;
pub(crate) mod group;
pub(crate) mod host_actions;
pub(crate) mod lifecycle;

mod resources;
use crate::scheduler;
pub(crate) use resources::ReadyResource;
pub(crate) use resources::ResourceLoad;
mod state;
pub(crate) mod web;
mod windows;

pub(crate) use state::State;

pub struct Runtime {
    owner: ThreadId,
    state: Mutex<State>,
    inbox: Arc<scheduler::Inbox>,
    provider_callback: Cell<bool>,
    pub(crate) ready_resources: std::cell::RefCell<std::collections::VecDeque<u64>>,
    pub(crate) ready_resource_results:
        std::cell::RefCell<std::collections::HashMap<u64, ReadyResource>>,
    driving: Cell<bool>,
    pumping: Cell<bool>,
    active_task: Cell<Option<host_actions::ActiveTask>>,
}
impl Runtime {
    pub(crate) fn new() -> Self {
        let state = State::default();
        Self {
            owner: thread::current().id(),
            inbox: state.inbox(),
            provider_callback: Cell::new(false),
            ready_resources: Default::default(),
            ready_resource_results: Default::default(),
            driving: Cell::new(false),
            pumping: Cell::new(false),
            active_task: Cell::new(None),
            state: Mutex::new(state),
        }
    }
    pub(crate) fn is_owner(&self) -> bool {
        self.owner == thread::current().id()
    }
    pub(crate) fn is_pumping(&self) -> bool {
        self.pumping.get() || self.driving.get()
    }
    pub(crate) fn in_provider_callback(&self) -> bool {
        self.provider_callback.get()
    }
    pub(crate) fn take_ready_resource(&self, id: u64) -> Option<ReadyResource> {
        self.ready_resource_results.borrow_mut().remove(&id)
    }
    pub(crate) fn access(
        &self,
        allow_closed: bool,
        operation: impl FnOnce(&mut State) -> i32,
    ) -> i32 {
        if !self.is_owner() {
            return ErrorCode::WrongThread as i32;
        }
        if self.provider_callback.get() {
            return ErrorCode::InvalidArgument as i32;
        }
        let Ok(mut state) = self.state.lock() else {
            return ErrorCode::Panic as i32;
        };
        if state.is_closed() && !allow_closed {
            return ErrorCode::Closed as i32;
        }
        let status = operation(&mut state);
        let settled = state.collect_waiters();
        let provider = state.closing_provider();
        drop(state);
        self.settle(settled, provider);
        status
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        let state = self.state.get_mut().unwrap_or_else(|e| e.into_inner());
        state.close();
        let settled = state.collect_waiters();
        let provider = state.closing_provider();
        self.settle(settled, provider);
    }
}
