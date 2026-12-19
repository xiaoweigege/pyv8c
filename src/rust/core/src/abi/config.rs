//! SDK-owned plans. Only the engine sees the internal WindowPlan layout.
//! Input strings and sink arguments are borrowed for the synchronous call.
use super::{boundary, operations::owned};
use crate::error::ErrorCode;
use pyv8c_idl::BrowserConfig;
use std::{
    ffi::{CStr, c_char, c_void},
    path::Path,
};

#[derive(Default)]
#[repr(C)]
pub struct Reply {
    status: i32,
    storage: u32,
    object: u64,
    data: *mut u8,
    size: usize,
}
const _: () = assert!(size_of::<Reply>() == 32 && std::mem::offset_of!(Reply, data) == 16);
type Sink = unsafe extern "C" fn(*mut c_void, u32, *const c_char, *const c_char);
fn respond(out: *mut Reply, call: impl FnOnce() -> Result<(u64, String), String>) -> i32 {
    boundary(|| {
        let Some(out) = (unsafe { out.as_mut() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        let (status, object, text) = match call() {
            Ok((id, text)) => (0, id, text),
            Err(message) => (ErrorCode::InvalidArgument as i32, 0, message),
        };
        let (data, size) = owned(text.into_bytes());
        *out = Reply {
            status,
            storage: 1,
            object,
            data,
            size,
        };
        0
    })
}
unsafe fn text<'a>(ptr: *const c_char) -> Result<&'a str, String> {
    if ptr.is_null() {
        return Err("null configuration input".into());
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .map_err(|e| e.to_string())
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nr_config_load(
    path: *const c_char,
    defaults: *const c_char,
    patch: *const c_char,
    config: *mut *mut BrowserConfig,
    out: *mut Reply,
) -> i32 {
    respond(out, || {
        let config = unsafe { config.as_mut() }.ok_or("missing config output")?;
        let value = BrowserConfig::from_input(
            Path::new(unsafe { text(path)? }),
            Path::new(unsafe { text(defaults)? }),
            if patch.is_null() {
                None
            } else {
                Some(unsafe { text(patch)? })
            },
        )
        .map_err(|e| format!("{e:#}"))?;
        let version = value.plan.chromium_version().to_owned();
        *config = Box::into_raw(Box::new(value));
        Ok((0, version))
    })
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nr_config_destroy(config: *mut BrowserConfig) {
    if !config.is_null() {
        drop(unsafe { Box::from_raw(config) })
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nr_config_environment(
    config: *const BrowserConfig,
    patch: *const c_char,
    data: *mut c_void,
    emit: Option<Sink>,
    out: *mut Reply,
) -> i32 {
    respond(out, || {
        let config = unsafe { config.as_ref() }.ok_or("missing config")?;
        let emit = emit.ok_or("missing output")?;
        let env = config
            .profile(if patch.is_null() {
                None
            } else {
                Some(unsafe { text(patch)? })
            })
            .map_err(|e| format!("{e:#}"))?;
        unsafe {
            emit(
                data,
                u32::MAX,
                env.user_agent.as_ptr(),
                env.accept_language.as_ptr(),
            )
        }
        for (id, value, frame) in env.extension_values() {
            unsafe {
                emit(
                    data,
                    *id,
                    value.as_ptr(),
                    frame.map_or(std::ptr::null(), CStr::as_ptr),
                )
            }
        }
        Ok((0, env.json().to_owned()))
    })
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nr_config_member(
    config: *const BrowserConfig,
    action: *const c_char,
    name: *const c_char,
    out: *mut Reply,
) -> i32 {
    respond(out, || {
        let config = unsafe { config.as_ref() }.ok_or("missing config")?;
        let id = config
            .plan
            .extension_id(unsafe { text(action)? }, unsafe { text(name)? })
            .map_err(|e| format!("{e:#}"))?;
        Ok((id.into(), String::new()))
    })
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nr_config_fixed(
    config: *const BrowserConfig,
    payload: *const c_char,
    data: *mut c_void,
    emit: Option<Sink>,
    out: *mut Reply,
) -> i32 {
    respond(out, || {
        let config = unsafe { config.as_ref() }.ok_or("missing config")?;
        let emit = emit.ok_or("missing output")?;
        let values = config
            .plan
            .fixed_values(unsafe { text(payload)? })
            .map_err(|e| format!("{e:#}"))?;
        for (id, value) in values {
            unsafe { emit(data, id, value.as_ptr(), std::ptr::null()) }
        }
        Ok((0, String::new()))
    })
}

impl Reply {
    pub(super) fn new(status: i32, object: u64, bytes: Vec<u8>) -> Self {
        let (data, size) = owned(bytes);
        Self {
            status,
            object,
            data,
            size,
            storage: 1,
        }
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nr_reply_free(out: Option<&mut Reply>) {
    if let Some(reply) = out {
        let old = std::mem::take(reply);
        if !old.data.is_null() {
            unsafe {
                drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(
                    old.data, old.size,
                )))
            }
        }
    }
}
