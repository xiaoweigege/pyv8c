use super::{Active, Bytes, Finish, Header};
use std::ffi::c_void;
pub struct Ticket {
    ptr: Option<std::ptr::NonNull<c_void>>,
    finish: Finish,
    active: Active,
}
// SAFETY: the core transfers one reply obligation to a worker.
unsafe impl Send for Ticket {}
impl Ticket {
    /// # Safety
    /// Caller must own the exclusive reply obligation and the two matching callbacks.
    pub unsafe fn new(ptr: *mut c_void, finish: Finish, active: Active) -> Option<Self> {
        Some(Self {
            ptr: Some(std::ptr::NonNull::new(ptr)?),
            finish,
            active,
        })
    }
    /// Submission failed: the caller retains the original reply obligation.
    pub fn reject(mut self) {
        self.ptr = None;
    }
    pub fn active(&self) -> bool {
        unsafe { (self.active)(self.ptr.unwrap().as_ptr()) }
    }
    pub fn reply(mut self, status: i32, headers: &[(String, Vec<u8>)], body: &[u8]) {
        let views: Vec<_> = headers
            .iter()
            .map(|(k, v)| Header {
                key: Bytes::new(k.as_bytes()),
                value: Bytes::new(v),
            })
            .collect();
        let ptr = self.ptr.take().unwrap();
        unsafe {
            (self.finish)(
                ptr.as_ptr(),
                status,
                views.as_ptr(),
                views.len(),
                Bytes::new(body),
            )
        }
    }
}
impl Drop for Ticket {
    fn drop(&mut self) {
        if let Some(ptr) = self.ptr.take() {
            unsafe { (self.finish)(ptr.as_ptr(), -1, std::ptr::null(), 0, Bytes::new(&[])) }
        }
    }
}
