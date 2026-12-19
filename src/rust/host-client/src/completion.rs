use crate::{
    error::{Result, check},
    ffi,
};
use std::sync::Arc;
// Shared ordinary-data queue. Drop requires all wait calls ended; Arc leases in
// the dispatcher enforce that. Closing is idempotent and wakes a blocked reader.
pub struct CompletionQueue {
    pub(crate) pointer: crate::handle::QueueHandle,
}
impl CompletionQueue {
    pub fn new() -> Result<Arc<Self>> {
        let mut pointer = std::ptr::null_mut();
        unsafe {
            check(ffi::nr_completion_create(&mut pointer))?;
        }
        Ok(Arc::new(Self {
            pointer: crate::handle::QueueHandle::new(pointer)?,
        }))
    }
    pub fn wait(&self) -> Result<u64> {
        let mut key = 0;
        unsafe {
            check(ffi::nr_completion_wait(self.pointer.raw(), &mut key))?;
        }
        Ok(key)
    }
    pub fn close(&self) {
        unsafe {
            ffi::nr_completion_close(self.pointer.raw());
        }
    }
}
impl Drop for CompletionQueue {
    fn drop(&mut self) {
        unsafe {
            ffi::nr_completion_destroy(self.pointer.raw());
        }
    }
}
