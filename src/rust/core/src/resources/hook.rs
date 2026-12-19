//! Nonblocking submission only. The foreign worker owns exactly one reply;
//! dropping the receiving future revokes it without waiting for foreign code.
use crate::{
    error::ErrorCode,
    resources::view::{ByteView, HeaderView, borrowed},
    scheduler::OperationPort,
};
use std::ffi::c_void;
use tokio::sync::oneshot;

type Finish = unsafe extern "C" fn(*mut c_void, i32, *const HeaderView, usize, ByteView);
type Active = unsafe extern "C" fn(*const c_void) -> bool;
pub type Submit = unsafe extern "C" fn(
    u64,
    ByteView,
    ByteView,
    *const HeaderView,
    usize,
    ByteView,
    *mut c_void,
    Finish,
    Active,
) -> i32;
#[derive(Clone, Copy)]
pub struct Hook {
    pub id: u64,
    pub submit: Submit,
}
type Reply = Result<Option<wreq::Response>, ErrorCode>;
struct Ticket {
    tx: oneshot::Sender<Reply>,
    port: OperationPort,
    limit: usize,
}
unsafe extern "C" fn active(ptr: *const c_void) -> bool {
    let t = unsafe { &*ptr.cast::<Ticket>() };
    t.port.is_active() && !t.tx.is_closed()
}
unsafe extern "C" fn finish(
    ptr: *mut c_void,
    status: i32,
    headers: *const HeaderView,
    count: usize,
    body: ByteView,
) {
    let ticket = unsafe { Box::from_raw(ptr.cast::<Ticket>()) };
    if !ticket.port.is_active() || ticket.tx.is_closed() {
        return;
    }
    let result = std::panic::catch_unwind(|| {
        if status == 0 {
            return Ok(None);
        }
        if !(200..=599).contains(&status) {
            return Err(ErrorCode::ProviderFailure);
        }
        if body.len > ticket.limit {
            return Err(ErrorCode::Overflow);
        }
        let mut response = http::Response::builder().status(status as u16);
        for h in unsafe { borrowed(headers, count)? } {
            response = response.header(unsafe { borrowed(h.name.data, h.name.len)? }, unsafe {
                borrowed(h.value.data, h.value.len)?
            });
        }
        response
            .body(unsafe { borrowed(body.data, body.len)? }.to_vec())
            .map(|r| Some(r.into()))
            .map_err(|_| ErrorCode::InvalidArgument)
    })
    .unwrap_or(Err(ErrorCode::Panic));
    let _ = ticket.tx.send(result);
}
impl Hook {
    pub(super) async fn run(
        self,
        request: super::http::Hop<'_>,

        port: &OperationPort,
        limit: usize,
    ) -> Reply {
        let (tx, rx) = oneshot::channel();
        {
            let views: Vec<_> = request
                .headers
                .iter()
                .map(|(k, v)| HeaderView {
                    name: ByteView::new(k.as_bytes()),
                    value: ByteView::new(v.as_bytes()),
                })
                .collect();
            let ticket = Box::into_raw(Box::new(Ticket {
                tx,
                port: port.clone(),
                limit,
            }));
            let status = unsafe {
                (self.submit)(
                    self.id,
                    ByteView::new(request.url.as_str().as_bytes()),
                    ByteView::new(request.method.as_bytes()),
                    views.as_ptr(),
                    views.len(),
                    ByteView::new(request.body),
                    ticket.cast(),
                    finish,
                    active,
                )
            };
            if status != 0 {
                unsafe {
                    drop(Box::from_raw(ticket));
                }
                return Err(if status == ErrorCode::Overflow as i32 {
                    ErrorCode::Overflow
                } else {
                    ErrorCode::ProviderFailure
                });
            }
        }
        rx.await.map_err(|_| ErrorCode::ProviderFailure)?
    }
}
