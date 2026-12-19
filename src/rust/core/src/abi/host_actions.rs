//! Owner-only synchronous host actions. No borrowed view survives its callback.
use crate::{error::ErrorCode, loading::Action, runtime::host_actions::Outcome};
use std::ffi::c_void;
pub const HOST_ACTION_ABI_VERSION: u32 = 11;
#[repr(C)]
#[derive(Default)]
pub struct View {
    data: *const u8,
    len: usize,
}
impl View {
    pub(super) fn new(value: &[u8]) -> Self {
        Self {
            data: value.as_ptr(),
            len: value.len(),
        }
    }
    pub(super) unsafe fn bytes(&self) -> Result<&[u8], ErrorCode> {
        unsafe { super::operations::bytes(self.data, self.len) }
    }
}
#[repr(C)]
pub struct HostActionView {
    kind: u32,
    reserved: u32,
    realm: u64,
    node: u64,
    url: View,
    source: View,
}
const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    assert!(size_of::<View>() == 16 && align_of::<View>() == 8);
    assert!(offset_of!(View, data) == 0 && offset_of!(View, len) == 8);
    assert!(size_of::<HostActionView>() == 56 && align_of::<HostActionView>() == 8);
    assert!(offset_of!(HostActionView, kind) == 0 && offset_of!(HostActionView, realm) == 8);
    assert!(offset_of!(HostActionView, node) == 16 && offset_of!(HostActionView, url) == 24);
    assert!(offset_of!(HostActionView, source) == 40);
};
pub(super) type Executor = unsafe extern "C" fn(*mut c_void, *const HostActionView) -> u32;
#[unsafe(no_mangle)]
pub extern "C" fn pyv8c_host_action_abi_version() -> u32 {
    HOST_ACTION_ABI_VERSION
}
pub(super) fn invoke(
    realm: u64,
    action: Action,
    executor: Executor,
    context: *mut c_void,
) -> Outcome {
    let mut view = HostActionView {
        kind: 0,
        reserved: 0,
        realm,
        node: 0,
        url: View::default(),
        source: View::default(),
    };
    (view.kind, view.node) = match &action {
        Action::ExecuteClassic { node, source, url } => {
            view.url = View::new(url);
            view.source = View::new(source);
            (1, *node)
        }
        Action::Load(node) => {
            view.source = View::new(b"load");
            (2, *node)
        }
        Action::Error(node) => {
            view.source = View::new(b"error");
            (2, *node)
        }
        Action::AttachFrame(_) => return Outcome::HostFailure,
        Action::ReadyChange => {
            view.source = View::new(b"readystatechange");
            (2, 0)
        }
        Action::DocumentParsed => {
            view.source = View::new(b"DOMContentLoaded");
            (2, 0)
        }
        Action::WindowLoad => {
            view.source = View::new(b"load");
            (2, 0)
        }
    };
    match unsafe { executor(context, &view) } {
        0 => Outcome::Completed,
        1 => Outcome::Exception,
        2 => Outcome::Terminated,
        _ => Outcome::HostFailure,
    }
}
