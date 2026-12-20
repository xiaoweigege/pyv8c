//! Page request snapshots. A worker lease owns one core reply, including on unwind.
use crate::{ExecutionGroup, Operation, error::Result, ffi};
use std::sync::Arc;
mod response;
mod ticket;
pub use response::{HttpResponse, decode as decode_response};
mod view;
pub use ticket::Ticket;
pub(crate) use view::View;
use view::views;
pub use view::{Active, Bytes, Finish, Header, Headers, Submit};
pub struct Request<B = Vec<u8>> {
    pub url: String,
    pub method: String,
    pub headers: Headers,
    pub body: B,
}
impl Request {
    /// # Safety
    /// Input views must be valid for this call and contain the normalized UTF-8 fields.
    pub unsafe fn copy(
        url: Bytes,
        method: Bytes,
        headers: *const Header,
        count: usize,
        body: Bytes,
    ) -> Self {
        unsafe {
            Self {
                url: url.text(),
                method: method.text(),
                headers: if count == 0 {
                    vec![]
                } else {
                    std::slice::from_raw_parts(headers, count)
                        .iter()
                        .map(|h| (h.key.text(), h.value.text()))
                        .collect()
                },
                body: body.owned(),
            }
        }
    }
}
pub struct Policy<'a> {
    pub cors_origin: Option<&'a str>,
    pub credentials: Credentials,
}
#[repr(u32)]
pub enum Credentials {
    Include = 1,
    SameOrigin = 2,
    Omit = 3,
}
impl ExecutionGroup {
    /// # Safety
    /// The optional nonblocking submission function must stay valid until Host shutdown.
    pub unsafe fn request(
        &self,
        request: Request<&[u8]>,
        policy: Policy<'_>,
        timeout: u64,
        hook: Option<(u64, Submit)>,
    ) -> Result<Arc<Operation>> {
        let headers = views(&request.headers);
        let input = View {
            url: Bytes::new(request.url.as_bytes()),
            method: Bytes::new(request.method.as_bytes()),
            headers: headers.as_ptr(),
            count: headers.len(),
            body: Bytes::new(request.body),
            initiator: Bytes::new(policy.cors_origin.unwrap_or_default().as_bytes()),
            redirect: 1,
            credentials: policy.credentials as u32,
            mode: if policy.cors_origin.is_some() { 2 } else { 0 },
            id: hook.map_or(0, |h| h.0),
            submit: hook.map(|h| h.1),
        };
        Operation::submit(|out| unsafe {
            ffi::nr_request(self.raw(), self.page.get(), &input, timeout, out)
        })
    }
}
