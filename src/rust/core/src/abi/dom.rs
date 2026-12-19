//! Version-16 C ABI buffers: input is borrowed for the call; output is freed by
//! dom_reply_free, in the same DLL that allocated it. No JS runs under the lock.
use super::boundary;
mod result;
use crate::Runtime;
use crate::error::ErrorCode;
use std::mem::{align_of, offset_of, size_of};

pub const DOM_ABI_VERSION: u32 = 16;

#[cfg(test)]
use crate::dom::command::DomNodeProperty;
use crate::dom::command::{Command, DomOperation};
#[repr(C)]
pub struct Text {
    pub data: *const u16,
    pub len: usize,
}
#[repr(C)]
pub struct Request {
    pub op: u32,
    pub target: u64,
    pub related: u64,
    pub number: u64,
    pub first: Text,
    pub second: Text,
}
#[repr(C)]
pub struct Reply {
    pub node: u64,
    pub number: u64,
    pub text: *mut u16,
    pub text_len: usize,
    pub ids: *mut u64,
    pub ids_len: usize,
}

#[repr(C)]
pub struct AbiInfo {
    pub version: u32,
    pub request_size: u32,
    pub reply_size: u32,
    pub text_size: u32,
}

const _: () = {
    assert!(size_of::<Text>() == 16 && align_of::<Text>() == 8);
    assert!(size_of::<Request>() == 64 && align_of::<Request>() == 8);
    assert!(size_of::<Reply>() == 48 && align_of::<Reply>() == 8);
    assert!(size_of::<AbiInfo>() == 16 && align_of::<AbiInfo>() == 4);
    assert!(size_of::<DomOperation>() == size_of::<u32>());
    assert!(size_of::<crate::dom::command::DomNodeProperty>() == size_of::<u64>());
    assert!(offset_of!(Request, op) == 0);
    assert!(offset_of!(Request, target) == 8);
    assert!(offset_of!(Request, first) == 32);
    assert!(offset_of!(Request, second) == 32 + size_of::<Text>());
    assert!(offset_of!(Request, related) == 16 && offset_of!(Request, number) == 24);
    assert!(offset_of!(Reply, node) == 0);
    assert!(offset_of!(Reply, text) == 16);
    assert!(offset_of!(Reply, ids) == 16 + size_of::<*mut u16>() + size_of::<usize>());
    assert!(offset_of!(AbiInfo, version) == 0 && offset_of!(AbiInfo, text_size) == 12);
    assert!(align_of::<Request>() == align_of::<u64>());
};
impl Default for Reply {
    fn default() -> Self {
        Self {
            node: 0,
            number: 0,
            text: std::ptr::null_mut(),
            text_len: 0,
            ids: std::ptr::null_mut(),
            ids_len: 0,
        }
    }
}
// Registration is one transaction: resolve the callback Agent before editing targets.
#[unsafe(no_mangle)]
/// # Safety
/// Filter and nested text buffers must be readable until return.
pub unsafe extern "C" fn pyv8c_dom_observe(
    runtime: &Runtime,
    observer: u64,
    target: u64,
    flags: u64,
    owner: u64,
    callback: u64,
    filter: *const Text,
    count: usize,
) -> i32 {
    boundary(|| {
        let invalid = ErrorCode::InvalidArgument as i32;
        let filter = if flags & 32 != 0 {
            if count == 0 {
                Some(Vec::new())
            } else {
                if filter.is_null()
                    || !filter.is_aligned()
                    || count > isize::MAX as usize / size_of::<Text>()
                {
                    return invalid;
                }
                let names = unsafe { std::slice::from_raw_parts(filter, count) };
                let Ok(names) = names
                    .iter()
                    .map(|s| unsafe { input(s) }.map(<[u16]>::to_vec))
                    .collect::<Result<Vec<_>, _>>()
                else {
                    return invalid;
                };
                Some(names)
            }
        } else if count == 0 {
            None
        } else {
            return invalid;
        };
        let options = crate::dom::Observation { flags, filter };
        runtime.access(false, |state| {
            let Some(agent) = state.agents.agent_for(callback) else {
                return ErrorCode::StaleDocument as i32;
            };
            state
                .dom_mut()
                .observe(observer, target, options, owner, callback, agent)
                .err()
                .unwrap_or(0)
        })
    })
}
fn owned<T>(v: Vec<T>) -> (*mut T, usize) {
    if v.is_empty() {
        return (std::ptr::null_mut(), 0);
    }
    let len = v.len();
    (Box::into_raw(v.into_boxed_slice()) as *mut T, len)
}
unsafe fn input(text: &Text) -> Result<&[u16], i32> {
    if text.len == 0 {
        return Ok(&[]);
    }
    if text.data.is_null() || !text.data.is_aligned() || text.len > isize::MAX as usize / 2 {
        return Err(ErrorCode::InvalidArgument as i32);
    }
    Ok(unsafe { std::slice::from_raw_parts(text.data, text.len) })
}

/// # Safety
/// All pointers must be valid and correctly aligned for this call. The runtime
/// must be live; output must be empty storage, not an unreleased previous reply.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_dom_call(
    runtime: *mut Runtime,
    request: *const Request,
    output: *mut Reply,
    host: *const super::loading::Host,
) -> i32 {
    boundary(|| {
        let Some(runtime) = (unsafe { runtime.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        let Some(req) = (unsafe { request.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        if output.is_null() {
            return ErrorCode::InvalidArgument as i32;
        }
        let (Ok(first), Ok(second)) = (unsafe { input(&req.first) }, unsafe { input(&req.second) })
        else {
            return ErrorCode::InvalidArgument as i32;
        };
        let Ok(op) = DomOperation::try_from(req.op) else {
            return ErrorCode::InvalidArgument as i32;
        };
        let result = runtime.web_dom(
            unsafe { host.as_ref() },
            Command {
                op,
                target: req.target,
                related: req.related,
                number: req.number,
                first,
                second,
            },
        );
        unsafe { write_reply(result, output) }
    })
}

/// The string belongs to the DLL and remains valid until unload.
#[unsafe(no_mangle)]
pub extern "C" fn pyv8c_dom_error_name(status: i32) -> *const std::ffi::c_char {
    use crate::dom::*;
    match status {
        INDEX_SIZE => c"IndexSizeError",
        INVALID_CHARACTER => c"InvalidCharacterError",
        HIERARCHY => c"HierarchyRequestError",
        NOT_FOUND => c"NotFoundError",
        SYNTAX => c"SyntaxError",
        UNSUPPORTED => c"NotSupportedError",
        _ => c"TypeError",
    }
    .as_ptr()
}

#[repr(C)]
pub struct Argument {
    tag: u32,
    scalar: u64,
    text: Text,
}
const _: () = {
    assert!(size_of::<Argument>() == 32 && align_of::<Argument>() == 8);
    assert!(offset_of!(Argument, scalar) == 8 && offset_of!(Argument, text) == 16);
};
unsafe fn decode(op: u32, args: &[Argument]) -> Option<crate::WebOperation<'_>> {
    use super::commands::WebTag;
    use pyv8c_idl::WebValue::*;
    crate::WebOperation::decode(
        op,
        args.iter().map(|arg| {
            let n = arg.scalar;
            let tag = WebTag::try_from(arg.tag).ok()?;
            if tag != WebTag::String && (arg.text.len != 0 || !arg.text.data.is_null()) {
                return None;
            }
            match tag {
                WebTag::Missing if n == 0 => Some(Missing),
                WebTag::Null if n == 0 => Some(Null),
                WebTag::String if n == 0 => unsafe { input(&arg.text) }.ok().map(String),
                WebTag::Boolean if n <= 1 => Some(Boolean(n != 0)),
                WebTag::Node if n != 0 => Some(Node(n)),
                WebTag::UnsignedLong => u32::try_from(n).ok().map(UnsignedLong),
                _ => None,
            }
        }),
    )
}
/// # Safety
/// Borrowed arguments and their UTF-16 buffers remain readable until return.
/// The sink and context are valid synchronously, never unwind, and retain no views.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_web_call(
    runtime: *mut Runtime,
    target: u64,
    op: u32,
    args: *const Argument,
    len: usize,
    context: *mut std::ffi::c_void,
    sink: Option<result::Sink>,
    host: *const super::loading::Host,
) -> i32 {
    boundary(|| {
        let invalid = ErrorCode::InvalidArgument as i32;
        let Some(runtime) = (unsafe { runtime.as_ref() }) else {
            return invalid;
        };
        let Some(sink) = sink else {
            return invalid;
        };
        if len > isize::MAX as usize / size_of::<Argument>() {
            return invalid;
        }
        let args = if len == 0 {
            &[][..]
        } else if args.is_null() || !args.is_aligned() {
            return invalid;
        } else {
            unsafe { std::slice::from_raw_parts(args, len) }
        };
        let Some(call) = (unsafe { decode(op, args) }) else {
            return invalid;
        };
        let value = match runtime.dispatch_web(unsafe { host.as_ref() }, target, call) {
            Ok(v) => v,
            Err(e) => return e,
        };
        // State is unlocked. Wrapping a returned Node can re-enter RetainObject.
        result::with_items(&value, |items| unsafe {
            sink(context, items.as_ptr(), items.len())
        })
        .unwrap_or_else(|e| e as i32)
    })
}
unsafe fn write_reply(result: Result<crate::dom::command::Output, i32>, output: *mut Reply) -> i32 {
    let value = match result {
        Ok(value) => value,
        Err(e) => return e,
    };
    let (text, text_len) = owned(value.text);
    let (ids, ids_len) = owned(value.ids);
    unsafe {
        output.write(Reply {
            node: value.node,
            number: value.number,
            text,
            text_len,
            ids,
            ids_len,
        })
    };
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn pyv8c_dom_abi_version() -> u32 {
    DOM_ABI_VERSION
}

/// # Safety
/// `out` must be a non-null, aligned, writable pointer to `AbiInfo`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_dom_abi_info(out: *mut AbiInfo) -> i32 {
    if out.is_null() {
        return ErrorCode::InvalidArgument as i32;
    }
    unsafe {
        out.write(AbiInfo {
            version: DOM_ABI_VERSION,
            request_size: size_of::<Request>() as u32,
            reply_size: size_of::<Reply>() as u32,
            text_size: size_of::<Text>() as u32,
        })
    };
    ErrorCode::Ok as i32
}

/// # Safety
/// Reply must be a live result from dom_call, freed exactly once. Does not free
/// node pins held by mutation records: release those IDs before freeing reply.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_dom_reply_free(reply: *mut Reply) {
    let Some(reply) = (unsafe { reply.as_mut() }) else {
        return;
    };
    if !reply.text.is_null() {
        unsafe {
            drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(
                reply.text,
                reply.text_len,
            )))
        };
    }
    if !reply.ids.is_null() {
        unsafe {
            drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(
                reply.ids,
                reply.ids_len,
            )))
        };
    }
    *reply = Reply::default();
}

#[cfg(test)]
mod tests;
