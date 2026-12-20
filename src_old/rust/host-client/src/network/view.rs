use std::ffi::c_void;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Bytes {
    data: *const u8,
    len: usize,
}
impl Bytes {
    pub(super) fn new(data: &[u8]) -> Self {
        Self {
            data: data.as_ptr(),
            len: data.len(),
        }
    }
    pub(super) unsafe fn owned(self) -> Vec<u8> {
        if self.len == 0 {
            vec![]
        } else {
            unsafe { std::slice::from_raw_parts(self.data, self.len) }.to_vec()
        }
    }
    pub(super) unsafe fn text(self) -> String {
        String::from_utf8(unsafe { self.owned() }).expect("validated request UTF-8")
    }
}
#[repr(C)]
pub struct Header {
    pub(super) key: Bytes,
    pub(super) value: Bytes,
}
pub type Headers = Vec<(String, String)>;
pub(super) fn views(headers: &Headers) -> Vec<Header> {
    headers
        .iter()
        .map(|(k, v)| Header {
            key: Bytes::new(k.as_bytes()),
            value: Bytes::new(v.as_bytes()),
        })
        .collect()
}
pub type Finish = unsafe extern "C" fn(*mut c_void, i32, *const Header, usize, Bytes);
pub type Active = unsafe extern "C" fn(*const c_void) -> bool;
pub type Submit = unsafe extern "C" fn(
    u64,
    Bytes,
    Bytes,
    *const Header,
    usize,
    Bytes,
    *mut c_void,
    Finish,
    Active,
) -> i32;
#[repr(C)]
pub(crate) struct View {
    pub(super) url: Bytes,
    pub(super) method: Bytes,
    pub(super) headers: *const Header,
    pub(super) count: usize,
    pub(super) body: Bytes,
    pub(super) initiator: Bytes,
    pub(super) redirect: u32,
    pub(super) credentials: u32,
    pub(super) mode: u32,
    pub(super) id: u64,
    pub(super) submit: Option<Submit>,
}
const _: () = assert!(std::mem::size_of::<View>() == 112 && std::mem::offset_of!(View, id) == 96);
