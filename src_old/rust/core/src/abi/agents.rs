use super::{boundary, output};
use crate::runtime::agents::WindowKey;
use crate::{Runtime, error::ErrorCode, runtime::lifecycle::DocumentToken};
pub const AGENT_ABI_VERSION: u32 = 3;

#[repr(C)]
#[derive(Default)]
pub struct AgentOrigin {
    kind: u32,
    reserved: u32,
    inherit_realm: u64,
    scheme: *const u8,
    scheme_len: usize,
    host: *const u8,
    host_len: usize,
    port: u16,
    padding: [u16; 3],
}
const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    assert!(size_of::<AgentOrigin>() == 56 && align_of::<AgentOrigin>() == 8);
    assert!(offset_of!(AgentOrigin, kind) == 0 && offset_of!(AgentOrigin, inherit_realm) == 8);
    assert!(offset_of!(AgentOrigin, scheme) == 16 && offset_of!(AgentOrigin, scheme_len) == 24);
    assert!(offset_of!(AgentOrigin, host) == 32 && offset_of!(AgentOrigin, host_len) == 40);
    assert!(offset_of!(AgentOrigin, port) == 48 && offset_of!(AgentOrigin, padding) == 50);
};
#[unsafe(no_mangle)]
pub extern "C" fn pyv8c_agent_abi_version() -> u32 {
    AGENT_ABI_VERSION
}
/// # Safety
/// Runtime is live and owner; name is borrowed for this call and output is writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_agent_access(
    runtime: *mut Runtime,
    caller: u64,
    target: u64,
    name: *const u8,
    len: usize,
    key_kind: u32,
    out: *mut u32,
) -> i32 {
    unsafe {
        output(runtime, out, false, |state| {
            let key = match key_kind {
                0 => WindowKey::Check,
                1 => WindowKey::Name(text(name, len)?),
                2 => WindowKey::ToStringTag,
                3 => WindowKey::HasInstance,
                4 => WindowKey::IsConcatSpreadable,
                5 => WindowKey::OtherSymbol,
                6 => WindowKey::Index,
                _ => return Err(ErrorCode::InvalidArgument),
            };
            Ok(state.agents.access(caller, target, key) as u32)
        })
    }
}
/// # Safety
/// Live owner Runtime. Write zero for shared queues or the last released Agent ID.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_agent_release(
    runtime: *mut Runtime,
    realm: u64,
    out: *mut u64,
) -> i32 {
    unsafe { output(runtime, out, false, |s| s.agents.release(realm)) }
}
unsafe fn text<'a>(data: *const u8, len: usize) -> Result<&'a str, ErrorCode> {
    if data.is_null() || len == 0 || len > 1024 {
        return Err(ErrorCode::InvalidArgument);
    }
    std::str::from_utf8(unsafe { std::slice::from_raw_parts(data, len) })
        .map_err(|_| ErrorCode::InvalidArgument)
}
/// # Safety
/// Live owner Runtime, aligned writable output; origin and its byte spans must
/// remain readable for this call. Inputs are copied and never retained.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_agent_bind(
    runtime: *mut Runtime,
    document: DocumentToken,
    realm: u64,
    origin: *const AgentOrigin,
    out: *mut u64,
) -> i32 {
    boundary(|| {
        let Some(o) = (unsafe { origin.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        if o.reserved != 0 || o.padding != [0; 3] {
            return ErrorCode::InvalidArgument as i32;
        }
        let tuple = match o.kind {
            0 | 2
                if o.scheme_len == 0
                    && o.host_len == 0
                    && o.port == 0
                    && ((o.kind == 0) == (o.inherit_realm == 0)) =>
            {
                None
            }
            1 if o.inherit_realm == 0 => {
                let (Ok(scheme), Ok(host)) = (unsafe { text(o.scheme, o.scheme_len) }, unsafe {
                    text(o.host, o.host_len)
                }) else {
                    return ErrorCode::InvalidArgument as i32;
                };
                Some((scheme.to_owned(), host.to_owned(), o.port))
            }
            _ => return ErrorCode::InvalidArgument as i32,
        };
        unsafe {
            output(runtime, out, false, |s| {
                s.bind_agent(document, realm, tuple, o.inherit_realm)
            })
        }
    })
}

impl AgentOrigin {
    pub(super) fn borrowed(origin: &crate::navigation::Origin) -> Self {
        use crate::navigation::Origin;
        match origin {
            Origin::Opaque => Self::default(),
            Origin::Inherit(parent) => Self {
                kind: 2,
                inherit_realm: *parent,
                ..Self::default()
            },
            Origin::Tuple(s, h, p) => Self {
                kind: 1,
                scheme: s.as_ptr(),
                scheme_len: s.len(),
                host: h.as_ptr(),
                host_len: h.len(),
                port: *p,
                ..Self::default()
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{align_of, offset_of, size_of};
    #[test]
    fn agent_origin_layout_matches_windows_x64_header() {
        assert_eq!(
            (size_of::<AgentOrigin>(), align_of::<AgentOrigin>()),
            (56, 8)
        );
        assert_eq!(offset_of!(AgentOrigin, kind), 0);
        assert_eq!(offset_of!(AgentOrigin, reserved), 4);
        assert_eq!(offset_of!(AgentOrigin, inherit_realm), 8);
        assert_eq!(offset_of!(AgentOrigin, scheme), 16);
        assert_eq!(offset_of!(AgentOrigin, scheme_len), 24);
        assert_eq!(offset_of!(AgentOrigin, host), 32);
        assert_eq!(offset_of!(AgentOrigin, host_len), 40);
        assert_eq!(offset_of!(AgentOrigin, port), 48);
        assert_eq!(offset_of!(AgentOrigin, padding), 50);
    }
}
