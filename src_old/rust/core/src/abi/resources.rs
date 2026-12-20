//! Resource ABI. Callbacks borrow views; workers must copy and clone ports.
use super::{
    action, boundary,
    operations::{OperationOptions, OperationReply, bytes, submission},
    output,
    scheduler::{DispatchHandles, WaiterHandle},
};
use crate::resources::websocket::{EventKind, Listener};
use crate::{
    Runtime,
    error::ErrorCode,
    resources::{ResourceJob, ResourceProvider, ResourceRequest, ResourceStats, StartResult},
    scheduler::{
        OperationPort,
        operations::{OperationHandle, OperationKind},
    },
};
use std::{ffi::c_void, sync::Arc};
pub const RESOURCE_ABI_VERSION: u32 = 11;

pub use crate::resources::view::{ByteView, HeaderView};
#[repr(C)]
pub struct ResourceRequestView {
    pub url: ByteView,
    pub method: ByteView,
    pub headers: *const HeaderView,
    pub headers_len: usize,
    pub body: ByteView,
    pub initiator: ByteView,
    pub redirect: u32,
    pub credentials: u32,
    pub mode: u32,
    pub hook_id: u64,
    pub hook: Option<crate::resources::hook::Submit>,
}
pub type StartCallback = unsafe extern "C" fn(
    *mut c_void,
    *const ResourceRequestView,
    *const OperationPort,
    *mut *mut c_void,
) -> i32;
pub type JobCallback = unsafe extern "C" fn(*mut c_void, *mut c_void) -> i32;
pub type CloseCallback = unsafe extern "C" fn(*mut c_void) -> i32;
#[repr(C)]
pub struct ResourceProviderCallbacks {
    pub context: *mut c_void,
    pub start: Option<StartCallback>,
    pub cancel: Option<JobCallback>,
    pub release: Option<JobCallback>,
    pub close: Option<CloseCallback>,
}
#[repr(C)]
pub struct ResourceLoadReply {
    pub operation: OperationHandle,
    pub dispatch: DispatchHandles,
}
#[repr(C)]
#[derive(Default)]
pub struct HttpResponseView {
    pub status: u32,
    pub reserved: u32,
    pub url: ByteView,
    pub body: ByteView,
    pub header_count: u64,
}
#[repr(C)]
#[derive(Default)]
pub struct HttpResponseHeaderView {
    pub name: ByteView,
    pub value: ByteView,
}
const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    assert!(size_of::<ResourceRequestView>() == 112 && align_of::<ResourceRequestView>() == 8);
    assert!(
        offset_of!(ResourceRequestView, url) == 0 && offset_of!(ResourceRequestView, method) == 16
    );
    assert!(offset_of!(ResourceRequestView, headers) == 32);
    assert!(offset_of!(ResourceRequestView, headers_len) == 40);
    assert!(offset_of!(ResourceRequestView, body) == 48);
    assert!(offset_of!(ResourceRequestView, initiator) == 64);
    assert!(offset_of!(ResourceRequestView, redirect) == 80);
    assert!(offset_of!(ResourceRequestView, credentials) == 84);
    assert!(offset_of!(ResourceRequestView, mode) == 88);
    assert!(
        offset_of!(ResourceRequestView, hook_id) == 96
            && offset_of!(ResourceRequestView, hook) == 104
    );
    assert!(
        size_of::<ResourceProviderCallbacks>() == 40
            && align_of::<ResourceProviderCallbacks>() == 8
    );
    assert!(size_of::<HttpResponseView>() == 48 && align_of::<HttpResponseView>() == 8);
    assert!(offset_of!(HttpResponseView, status) == 0 && offset_of!(HttpResponseView, url) == 8);
    assert!(
        offset_of!(HttpResponseView, body) == 24
            && offset_of!(HttpResponseView, header_count) == 40
    );
    assert!(size_of::<HttpResponseHeaderView>() == 32 && align_of::<HttpResponseHeaderView>() == 8);
    assert!(
        offset_of!(ResourceProviderCallbacks, context) == 0
            && offset_of!(ResourceProviderCallbacks, start) == 8
    );
    assert!(
        offset_of!(ResourceProviderCallbacks, cancel) == 16
            && offset_of!(ResourceProviderCallbacks, release) == 24
    );
    assert!(offset_of!(ResourceProviderCallbacks, close) == 32);
    assert!(size_of::<ResourceLoadReply>() == 32 && align_of::<ResourceLoadReply>() == 8);
    assert!(
        offset_of!(ResourceLoadReply, operation) == 0
            && offset_of!(ResourceLoadReply, dispatch) == 16
    );
};
struct Callbacks {
    context: usize,
    start: StartCallback,
    cancel: JobCallback,
    release: JobCallback,
    close: CloseCallback,
}
struct CallbackJob {
    provider: Arc<Callbacks>,
    job: usize,
}
impl ResourceJob for CallbackJob {
    fn cancel(&mut self) -> Result<(), i32> {
        status(unsafe {
            (self.provider.cancel)(
                self.provider.context as *mut c_void,
                self.job as *mut c_void,
            )
        })
    }
    fn release(self: Box<Self>) -> Result<(), i32> {
        status(unsafe {
            (self.provider.release)(
                self.provider.context as *mut c_void,
                self.job as *mut c_void,
            )
        })
    }
}
struct CallbackProvider(Arc<Callbacks>);
fn status(code: i32) -> Result<(), i32> {
    if code == 0 { Ok(()) } else { Err(code) }
}
impl ResourceProvider for CallbackProvider {
    fn start(&self, request: ResourceRequest, port: &OperationPort) -> StartResult {
        let headers: Vec<_> = request
            .headers
            .iter()
            .map(|(name, value)| HeaderView {
                name: ByteView::new(name.as_bytes()),
                value: ByteView::new(value.as_bytes()),
            })
            .collect();
        let view = ResourceRequestView {
            url: ByteView::new(request.url.as_bytes()),
            method: ByteView::new(request.method.as_bytes()),
            headers: headers.as_ptr(),
            headers_len: headers.len(),
            body: ByteView::new(&request.body),
            initiator: ByteView::new(request.policy.initiator.as_bytes()),
            redirect: request.policy.redirect as u32,
            credentials: request.policy.credentials as u32,
            mode: request.policy.mode as u32,
            hook_id: 0,
            hook: None,
        };
        let mut job = std::ptr::null_mut();
        let error = unsafe { (self.0.start)(self.0.context as *mut c_void, &view, port, &mut job) };
        StartResult {
            error,
            job: if job.is_null() {
                None
            } else {
                Some(Box::new(CallbackJob {
                    provider: self.0.clone(),
                    job: job as usize,
                }))
            },
        }
    }
    fn close(&self) -> Result<(), i32> {
        status(unsafe { (self.0.close)(self.0.context as *mut c_void) })
    }
}
unsafe fn text(view: ByteView) -> Result<String, ErrorCode> {
    std::str::from_utf8(unsafe { bytes(view.data, view.len)? })
        .map(str::to_owned)
        .map_err(|_| ErrorCode::InvalidArgument)
}
use crate::resources::token;
pub(super) unsafe fn snapshot(
    view: *const ResourceRequestView,
) -> Result<ResourceRequest, ErrorCode> {
    let view = unsafe { view.as_ref() }.ok_or(ErrorCode::InvalidArgument)?;
    let url = unsafe { text(view.url)? };
    let method = unsafe { text(view.method)? };
    if url.is_empty() || !token(&method) || url.contains(['\r', '\n', '\0']) {
        return Err(ErrorCode::InvalidArgument);
    }
    let headers = unsafe { crate::resources::view::borrowed(view.headers, view.headers_len)? };
    let headers = headers
        .iter()
        .map(|header| {
            let name = unsafe { text(header.name)? };
            let value = unsafe { text(header.value)? };
            if !token(&name) || value.contains(['\r', '\n', '\0']) {
                return Err(ErrorCode::InvalidArgument);
            }
            Ok((name, value))
        })
        .collect::<Result<_, _>>()?;
    use crate::resources::policy::{Credentials, Mode, Options, Redirect};
    let policy = Options {
        hook: view.hook.map(|submit| crate::resources::hook::Hook {
            submit,
            id: view.hook_id,
        }),
        initiator: unsafe { text(view.initiator)? },
        redirect: *[Redirect::Manual, Redirect::Follow, Redirect::Error]
            .get(view.redirect as usize)
            .ok_or(ErrorCode::InvalidArgument)?,
        credentials: *[
            Credentials::Explicit,
            Credentials::Include,
            Credentials::SameOrigin,
            Credentials::Omit,
        ]
        .get(view.credentials as usize)
        .ok_or(ErrorCode::InvalidArgument)?,
        mode: *[Mode::Transport, Mode::SameOrigin, Mode::Cors]
            .get(view.mode as usize)
            .ok_or(ErrorCode::InvalidArgument)?,
    };
    Ok(ResourceRequest {
        policy,
        url,
        method,
        headers,
        body: unsafe { bytes(view.body.data, view.body.len)? }.to_vec(),
    })
}
#[unsafe(no_mangle)]
pub extern "C" fn pyv8c_resource_abi_version() -> u32 {
    RESOURCE_ABI_VERSION
}

/// # Safety
/// Reply data remains alive until the caller releases its operation reply.
/// Output borrows url/body from that data and must not outlive it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_http_response_view(
    reply: *const super::operations::OperationReply,
    out: *mut HttpResponseView,
) -> i32 {
    boundary(|| {
        let Some(reply) = (unsafe { reply.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        if out.is_null()
            || reply.info.kind != OperationKind::Resource as u32
            || reply.info.state != crate::scheduler::operations::OperationState::Completed as u32
        {
            return ErrorCode::InvalidArgument as i32;
        }
        let data = unsafe { super::operations::bytes(reply.data, reply.data_len) };
        let Ok(data) = data else {
            return ErrorCode::InvalidArgument as i32;
        };
        let Ok(response) = crate::resources::response::decode_view(data) else {
            return ErrorCode::InvalidArgument as i32;
        };
        let _header_count = response.headers.len();
        unsafe {
            out.write(HttpResponseView {
                status: response.status.into(),
                reserved: 0,
                url: ByteView::new(response.url),
                body: ByteView::new(response.body),
                header_count: response.headers.len() as u64,
            });
        }
        0
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_http_response_headers(
    reply: *const OperationReply,
    out: *mut HttpResponseHeaderView,
    capacity: usize,
) -> i32 {
    boundary(|| {
        let Some(reply) = (unsafe { reply.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        if capacity != 0 && out.is_null() {
            return ErrorCode::InvalidArgument as i32;
        }
        let data = unsafe { super::operations::bytes(reply.data, reply.data_len) };
        let Ok(data) = data else {
            return ErrorCode::InvalidArgument as i32;
        };
        let Ok(response) = crate::resources::response::decode_view(data) else {
            return ErrorCode::InvalidArgument as i32;
        };
        if capacity < response.headers.len() {
            return ErrorCode::Overflow as i32;
        }
        for (index, (name, value)) in response.headers.into_iter().enumerate() {
            unsafe {
                out.add(index).write(HttpResponseHeaderView {
                    name: ByteView::new(name),
                    value: ByteView::new(value),
                });
            }
        }
        0
    })
}

/// # Safety
/// Owner runtime and empty output. The ready result is consumed exactly once;
/// all returned buffers are owned by this DLL and require operation_reply_free.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_resource_ready_take(
    runtime: *mut Runtime,
    operation: OperationHandle,
    out: *mut OperationReply,
) -> i32 {
    boundary(|| {
        let Some(runtime) = (unsafe { runtime.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        if !runtime.is_owner() || out.is_null() {
            return ErrorCode::InvalidArgument as i32;
        }
        let Some(ready) = runtime.take_ready_resource(operation.id) else {
            return ErrorCode::Pending as i32;
        };
        let data = if ready.data.is_empty() {
            (std::ptr::null_mut(), 0)
        } else {
            let len = ready.data.len();
            (Box::into_raw(ready.data.into_boxed_slice()) as *mut u8, len)
        };
        let label = if ready.label.is_empty() {
            (std::ptr::null_mut(), 0)
        } else {
            let len = ready.label.len();
            (
                Box::into_raw(ready.label.into_boxed_slice()) as *mut u8,
                len,
            )
        };
        unsafe {
            out.write(OperationReply {
                info: ready.info,
                data: data.0,
                data_len: data.1,
                label: label.0,
                label_len: label.1,
            });
        }
        0
    })
}
use crate::runtime::lifecycle::Handle;
#[repr(C)]
pub struct HttpOptions {
    pub proxy: ByteView,
    pub ca_pem: ByteView,
    pub max_body: usize,
    pub chrome_major: u32,
    pub reserved: u32,
}
/// # Safety
/// Owner Runtime, borrowed options and byte slices valid for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_http_configure(
    runtime: *mut Runtime,
    profile: crate::runtime::lifecycle::Handle,
    options: *const HttpOptions,
) -> i32 {
    boundary(|| {
        let Some(owner) = (unsafe { runtime.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        if !owner.is_owner() {
            return ErrorCode::WrongThread as i32;
        }
        let build = || unsafe {
            let options = options.as_ref().ok_or(ErrorCode::InvalidArgument)?;
            if options.reserved != 0 {
                return Err(ErrorCode::InvalidArgument);
            }
            let proxy = text(options.proxy)?;
            let config = crate::resources::http::HttpConfig {
                proxy: &proxy,
                ca: bytes(options.ca_pem.data, options.ca_pem.len)?,
                chrome_major: options.chrome_major,
                max_body: options.max_body,
            };
            Ok((config.client()?, config.max_body))
        };
        match build() {
            Ok((client, limit)) => unsafe {
                action(runtime, |state| {
                    state.configure_http(profile, client, limit)
                })
            },
            Err(e) => e as i32,
        }
    })
}
/// # Safety
/// Owner Runtime; callbacks valid until close. On success context ownership is
/// transferred. Callbacks must not unwind, block, or reenter Runtime APIs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_resource_provider_install(
    runtime: *mut Runtime,
    callbacks: *const ResourceProviderCallbacks,
) -> i32 {
    unsafe {
        action(runtime, |state| {
            let c = callbacks.as_ref().ok_or(ErrorCode::InvalidArgument)?;
            let callbacks = Callbacks {
                context: c.context as usize,
                start: c.start.ok_or(ErrorCode::InvalidArgument)?,
                cancel: c.cancel.ok_or(ErrorCode::InvalidArgument)?,
                release: c.release.ok_or(ErrorCode::InvalidArgument)?,
                close: c.close.ok_or(ErrorCode::InvalidArgument)?,
            };
            state.install_provider(Arc::new(CallbackProvider(Arc::new(callbacks))))
        })
    }
}
/// # Safety
/// Owner Runtime and valid borrowed inputs; out must be aligned empty storage.
/// Result 0 means accepted: even a startup failure returns a ready failed waiter.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_resource_start(
    runtime: *mut Runtime,
    options: *const OperationOptions,
    request: *const ResourceRequestView,
    out: *mut ResourceLoadReply,
) -> i32 {
    unsafe { start(runtime, options, || snapshot(request), None, out) }
}
type SocketCallback = unsafe extern "C" fn(*mut c_void, OperationHandle, u32, ByteView);
/// # Safety
/// Same inputs as resource_start. Callback and context live until terminal waiter
/// notification. Owner-only callback must not unwind, block or reenter Runtime.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_websocket_start(
    runtime: *mut Runtime,
    options: *const OperationOptions,
    request: *const ResourceRequestView,
    callback: Option<SocketCallback>,
    context: *mut c_void,
    out: *mut ResourceLoadReply,
) -> i32 {
    let Some(callback) = callback else {
        return ErrorCode::InvalidArgument as i32;
    };
    let address = context as usize;
    let listener: Listener = Arc::new(move |operation, kind, data| unsafe {
        callback(
            address as *mut c_void,
            operation,
            kind as u32,
            ByteView::new(data),
        )
    });
    unsafe { start(runtime, options, || snapshot(request), Some(listener), out) }
}
/// # Safety
/// Owner Runtime. The borrowed data must be valid for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_websocket_send(
    runtime: *mut Runtime,
    operation: OperationHandle,
    kind: u32,
    data: ByteView,
) -> i32 {
    let kind = match kind {
        2 => EventKind::Text,
        3 => EventKind::Binary,
        _ => return ErrorCode::InvalidArgument as i32,
    };
    unsafe {
        action(runtime, |state| {
            state.socket_send(operation, kind, bytes(data.data, data.len)?, 0, 0)
        })
    }
}
/// # Safety
/// Owner Runtime. The borrowed reason must be valid for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_websocket_close(
    runtime: *mut Runtime,
    operation: OperationHandle,
    code: u16,
    reason: ByteView,
    deadline: u64,
) -> i32 {
    unsafe {
        action(runtime, |state| {
            state.socket_send(
                operation,
                EventKind::Close,
                bytes(reason.data, reason.len)?,
                code,
                deadline,
            )
        })
    }
}
/// # Safety
/// Live owner runtime, borrowed strings and writable result.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_page_resource_start(
    runtime: *mut Runtime,
    target: Handle,
    deadline: u64,
    url: ByteView,
    base: ByteView,
    kind: u32,
    out: *mut ResourceLoadReply,
) -> i32 {
    boundary(|| {
        let Some(rt) = (unsafe { runtime.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        use crate::resources::policy::Credentials;
        let fetch = match kind {
            0 => None,
            1 => Some(Credentials::SameOrigin),
            2 => Some(Credentials::Include),
            3 => Some(Credentials::Omit),
            _ => return ErrorCode::InvalidArgument as i32,
        };
        if out.is_null() {
            return ErrorCode::InvalidArgument as i32;
        }
        let request = (|| unsafe { ResourceRequest::page(text(url)?, text(base)?, fetch) })();
        let request = match request {
            Ok(v) => v,
            Err(e) => return e as i32,
        };
        export_load(rt.page_resource(target, deadline, request, true), out)
    })
}
fn export_load(
    result: Result<crate::runtime::ResourceLoad, i32>,
    out: *mut ResourceLoadReply,
) -> i32 {
    match result {
        Ok(load) => {
            unsafe {
                out.write(ResourceLoadReply {
                    operation: load.operation,
                    dispatch: DispatchHandles {
                        port: Box::into_raw(Box::new(load.port)),
                        waiter: Box::into_raw(Box::new(WaiterHandle(load.waiter))),
                    },
                });
            }
            0
        }
        Err(e) => e,
    }
}
unsafe fn start(
    runtime: *mut Runtime,
    options: *const OperationOptions,
    request: impl FnOnce() -> Result<ResourceRequest, ErrorCode>,
    listener: Option<Listener>,
    out: *mut ResourceLoadReply,
) -> i32 {
    boundary(|| {
        let Some(runtime) = (unsafe { runtime.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        if !runtime.is_owner() {
            return ErrorCode::WrongThread as i32;
        }
        if out.is_null() {
            return ErrorCode::InvalidArgument as i32;
        }
        let input = (|| unsafe { Ok::<_, ErrorCode>((submission(options)?, request()?)) })();
        let (submission, request) = match input {
            Ok(input) => input,
            Err(e) => return e as i32,
        };
        if submission.kind != OperationKind::Resource
            || (listener.is_some() && request.policy.hook.is_some())
        {
            return ErrorCode::InvalidArgument as i32;
        }
        export_load(runtime.start_resource(submission, request, listener), out)
    })
}
/// # Safety
/// Owner Runtime and aligned writable output. Valid after close, before destroy.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_resource_stats(
    runtime: *mut Runtime,
    out: *mut ResourceStats,
) -> i32 {
    unsafe { output(runtime, out, true, |state| Ok(state.resource_stats())) }
}

#[cfg(test)]
mod tests;
