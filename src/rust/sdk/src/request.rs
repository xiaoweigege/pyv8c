//! Borrow v16 request views for one call. Only Rust-owned snapshots cross threads.
use crate::INVALID;
use pyv8c_core::{Request, Response};
use std::{ffi::c_void, mem::offset_of, slice};

const NOT_SUPPORTED: i32 = 10;
const OVERFLOW: i32 = 2;

#[repr(C)]
struct Bytes {
    data: *const u8,
    len: usize,
}
#[repr(C)]
struct Header {
    name: Bytes,
    value: Bytes,
}
#[repr(C)]
pub(super) struct RequestView {
    url: Bytes,
    method: Bytes,
    headers: *const Header,
    headers_len: usize,
    body: Bytes,
    initiator: Bytes,
    redirect: u32,
    credentials: u32,
    mode: u32,
    hook_id: u64,
    hook: *const c_void,
}
const _: () = assert!(
    size_of::<Bytes>() == 16
        && size_of::<Header>() == 32
        && size_of::<RequestView>() == 112
        && align_of::<RequestView>() == 8
        && offset_of!(RequestView, headers) == 32
        && offset_of!(RequestView, body) == 48
        && offset_of!(RequestView, redirect) == 80
        && offset_of!(RequestView, hook_id) == 96
        && offset_of!(RequestView, hook) == 104
);

// The foreign caller guarantees readable initialized storage for this call.
unsafe fn view<'a, T>(data: *const T, len: usize) -> Result<&'a [T], i32> {
    if len == 0 {
        return Ok(&[]);
    }
    let size = len.checked_mul(size_of::<T>()).ok_or(OVERFLOW)?;
    if data.is_null()
        || !data.is_aligned()
        || size > isize::MAX as usize
        || data.addr().checked_add(size).is_none()
    {
        return Err(INVALID);
    }
    Ok(unsafe { slice::from_raw_parts(data, len) })
}

impl RequestView {
    /// All input pointers must remain readable for this call only.
    pub(super) unsafe fn snapshot(&self) -> Result<Request, i32> {
        if self.redirect > 2 || self.credentials > 3 || self.mode > 2 {
            return Err(INVALID);
        }
        // Follow redirects, include credentials, transport response. Never
        // silently ignore a callback or downgrade a requested origin policy.
        if self.redirect != 1
            || self.credentials != 1
            || self.mode != 0
            || self.initiator.len != 0
            || self.hook_id != 0
            || !self.hook.is_null()
        {
            return Err(NOT_SUPPORTED);
        }
        let text = |b: &Bytes| {
            let data = unsafe { view(b.data, b.len) }?;
            std::str::from_utf8(data)
                .map(str::to_owned)
                .map_err(|_| INVALID)
        };
        let headers = unsafe { view(self.headers, self.headers_len) }?;
        Ok(Request {
            url: text(&self.url)?,
            method: text(&self.method)?,
            headers: headers
                .iter()
                .map(|h| Ok((text(&h.name)?, text(&h.value)?)))
                .collect::<Result<_, i32>>()?,
            body: unsafe { view(self.body.data, self.body.len) }?.to_vec(),
        })
    }
}

/// HPR1 uses little-endian lengths for URL and headers, then a raw byte body.
pub(super) fn encode(response: &Response) -> Result<Vec<u8>, i32> {
    fn length(out: &mut Vec<u8>, n: usize) -> Result<(), i32> {
        out.extend_from_slice(&u32::try_from(n).map_err(|_| OVERFLOW)?.to_le_bytes());
        Ok(())
    }
    fn field(out: &mut Vec<u8>, bytes: &[u8]) -> Result<(), i32> {
        length(out, bytes.len())?;
        out.extend_from_slice(bytes);
        Ok(())
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"HPR1");
    out.extend_from_slice(&response.status.to_le_bytes());
    field(&mut out, response.url.as_bytes())?;
    length(&mut out, response.headers.len())?;
    for (name, value) in &response.headers {
        field(&mut out, name.as_bytes())?;
        field(&mut out, value)?;
    }
    out.extend_from_slice(&response.body);
    Ok(out)
}
