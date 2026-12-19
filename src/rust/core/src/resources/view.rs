use crate::error::ErrorCode;
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ByteView {
    pub data: *const u8,
    pub len: usize,
}
impl ByteView {
    pub(crate) fn new(bytes: &[u8]) -> Self {
        Self {
            data: bytes.as_ptr(),
            len: bytes.len(),
        }
    }
}
#[repr(C)]
pub struct HeaderView {
    pub name: ByteView,
    pub value: ByteView,
}
const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    assert!(size_of::<ByteView>() == 16 && align_of::<ByteView>() == 8);
    assert!(offset_of!(ByteView, data) == 0 && offset_of!(ByteView, len) == 8);
    assert!(size_of::<HeaderView>() == 32 && align_of::<HeaderView>() == 8);
    assert!(offset_of!(HeaderView, name) == 0 && offset_of!(HeaderView, value) == 16);
};

/// Caller guarantees the backing allocation remains readable for the borrow.
pub(crate) unsafe fn borrowed<'a, T>(p: *const T, n: usize) -> Result<&'a [T], ErrorCode> {
    if n == 0 {
        return Ok(&[]);
    }
    if p.is_null()
        || !p.is_aligned()
        || n.checked_mul(std::mem::size_of::<T>())
            .is_none_or(|bytes| bytes > isize::MAX as usize)
    {
        return Err(ErrorCode::InvalidArgument);
    }
    Ok(unsafe { std::slice::from_raw_parts(p, n) })
}
