use crate::error::{Error, Result, check};
use crate::{ffi, protocol};
pub(crate) fn string(value: &str) -> Result<std::ffi::CString> {
    std::ffi::CString::new(value).map_err(|_| Error {
        status: protocol::Status::InvalidArgument as i32,
        message: "字符串不能包含 NUL".into(),
    })
}
pub(crate) fn reply(call: impl FnOnce(*mut ffi::Reply) -> i32) -> Result<(u64, String)> {
    binary_reply(call).map(|(id, data)| (id, String::from_utf8_lossy(&data).into_owned()))
}
/// Immutable Host DLL allocation. The final reader may release it on any
/// thread without an operation, Runtime, Python interpreter or V8 owner.
pub struct ReplyBytes(ffi::Reply);
// SAFETY: Only the Host writes during construction. No mutable pointer is
// exposed, and the originating DLL accepts release from any thread.
unsafe impl Send for ReplyBytes {}
unsafe impl Sync for ReplyBytes {}
impl std::ops::Deref for ReplyBytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        if self.0.size == 0 {
            return &[];
        }
        unsafe { std::slice::from_raw_parts(self.0.data, self.0.size) }
    }
}
impl Drop for ReplyBytes {
    fn drop(&mut self) {
        unsafe { ffi::nr_reply_free(&mut self.0) }
    }
}
pub(crate) fn binary_reply(call: impl FnOnce(*mut ffi::Reply) -> i32) -> Result<(u64, ReplyBytes)> {
    let mut bytes = ReplyBytes(ffi::Reply::default());
    check(call(&mut bytes.0))?;
    if bytes.0.status != 0 {
        if bytes.is_empty() {
            check(bytes.0.status)?;
        }
        return Err(Error {
            status: bytes.0.status,
            message: String::from_utf8_lossy(&bytes).into_owned(),
        });
    }
    Ok((bytes.0.object, bytes))
}
