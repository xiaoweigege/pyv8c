use crate::CompletionQueue;
use crate::{
    binary_reply,
    error::{Error, Result, check},
    ffi,
    protocol::Status,
};
use std::{
    sync::{Arc, Condvar, Mutex},
    time::Instant,
};
// The native mailbox is single-consumer. Only the elected reader enters
// nr_operation_wait; followers wait on their own deadlines without holding it.
enum ResultState {
    Idle,
    Reading,
    Ready(Result<Arc<crate::ReplyBytes>>),
}

pub struct Operation {
    pointer: crate::handle::OperationHandle,
    result: Mutex<ResultState>,
    changed: Condvar,
}
impl Operation {
    pub fn subscribe(&self, queue: &CompletionQueue, key: u64) -> Result<()> {
        unsafe {
            check(ffi::nr_operation_subscribe(
                self.pointer.raw(),
                queue.pointer.raw(),
                key,
            ))
        }
    }
    pub(crate) fn submit(
        call: impl FnOnce(*mut *mut crate::handle::HostOperation) -> i32,
    ) -> Result<Arc<Self>> {
        let mut pointer = std::ptr::null_mut();
        check(call(&mut pointer))?;
        Ok(Arc::new(Self {
            pointer: crate::handle::OperationHandle::new(pointer)?,
            result: Mutex::new(ResultState::Idle),
            changed: Condvar::new(),
        }))
    }
    pub fn trace_wait_timeout(&self) {
        unsafe { ffi::nr_operation_trace_timeout(self.pointer.raw()) }
    }
    pub fn cancel(&self) -> Result<()> {
        let status = unsafe { ffi::nr_operation_cancel(self.pointer.raw()) };
        if [
            Status::Ok as i32,
            Status::Closed as i32,
            Status::AlreadySettled as i32,
        ]
        .contains(&status)
        {
            Ok(())
        } else {
            check(status)
        }
    }
    pub fn result_until(&self, deadline: Instant) -> Result<Arc<crate::ReplyBytes>> {
        self.read_result(Some(deadline))
    }

    // The completion dispatcher already has a notification. It may have to
    // join a concurrent reader publishing the reply, but must not poll the host.
    pub fn notified_result(&self) -> Result<Arc<crate::ReplyBytes>> {
        self.read_result(None)
    }

    fn read_result(&self, deadline: Option<Instant>) -> Result<Arc<crate::ReplyBytes>> {
        let mut state = self.result.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            match &*state {
                ResultState::Ready(value) => return value.clone(),
                ResultState::Idle => {
                    *state = ResultState::Reading;
                    break;
                }
                ResultState::Reading => {
                    state = if let Some(end) = deadline {
                        let remaining = end.saturating_duration_since(Instant::now());
                        if remaining.is_zero() {
                            return Err(Error {
                                status: Status::Pending as i32,
                                message: String::new(),
                            });
                        }
                        self.changed
                            .wait_timeout(state, remaining)
                            .unwrap_or_else(|e| e.into_inner())
                            .0
                    } else {
                        self.changed.wait(state).unwrap_or_else(|e| e.into_inner())
                    };
                }
            }
        }
        drop(state);
        let timeout = deadline.map_or(0, |end| {
            end.saturating_duration_since(Instant::now())
                .as_nanos()
                .min(u64::MAX as u128) as u64
        });
        let value =
            binary_reply(|out| unsafe { ffi::nr_operation_wait(self.pointer.raw(), timeout, out) })
                .map(|r| Arc::new(r.1));
        let mut state = self.result.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(&value, Err(error) if error.status == Status::Pending as i32) {
            *state = ResultState::Idle;
            self.changed.notify_one();
        } else {
            *state = ResultState::Ready(value.clone());
            self.changed.notify_all();
        }
        value
    }
}
impl Drop for Operation {
    fn drop(&mut self) {
        unsafe {
            ffi::nr_operation_cancel(self.pointer.raw());
            ffi::nr_operation_destroy(self.pointer.raw());
        }
    }
}
