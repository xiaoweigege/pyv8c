//! Opaque command endpoints only. No V8 object may use these handles.
use crate::error::{Error, Result};
use crate::protocol::Status;
use std::ptr::NonNull;

macro_rules! endpoint {
    ($name:ident,$raw:ident) => {
        pub(crate) enum $raw {}
        pub(crate) struct $name(NonNull<$raw>);
        impl $name {
            pub(crate) fn new(ptr: *mut $raw) -> Result<Self> {
                NonNull::new(ptr).map(Self).ok_or_else(|| Error {
                    status: Status::Panic as i32,
                    message: concat!("null endpoint: ", stringify!($raw)).into(),
                })
            }
            pub(crate) fn raw(&self) -> *mut $raw {
                self.0.as_ptr()
            }
        }
        // SAFETY: Host serializes cross-thread commands. The enclosing owner
        // destroys the endpoint only after its last lease, never on close.
        unsafe impl Send for $name {}
        unsafe impl Sync for $name {}
    };
}
endpoint!(BrowserHandle, BrowserHost);
endpoint!(PageHandle, PageHost);
endpoint!(OperationHandle, HostOperation);
endpoint!(QueueHandle, Queue);
