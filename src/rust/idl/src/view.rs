//! Borrowed ABI v8. The lifetime ties all seven slices to the same plan.
use crate::ResolvedPlan;
use std::{ffi::c_void, marker::PhantomData, mem::offset_of};
include!(concat!(env!("OUT_DIR"), "/install.rs"));
#[derive(Debug)]
#[repr(C)]
pub(crate) struct Interface {
    pub name: u32,
    pub first: u32,
    pub count: u16,
    pub parent: i16,
    pub constructor: u16,
    pub flags: u8,
    pub length: u8,
    pub prototype_flags: u8,
    pub shape: u8,
    pub phase: InstallPhase,
    pub target: CallTarget,
    pub template_first: u32,
    pub template_count: u16,
    pub prototype_start: u16,
    pub prototype_count: u16,
    pub receiver: Receiver,
    pub template_policy: TemplatePolicy,
}
#[derive(Debug)]
#[repr(C)]
pub(crate) struct Member {
    pub name: u32,
    pub value: u32,
    pub callback: u16,
    pub setter: u16,
    pub kind: Kind,
    pub destination: Destination,
    pub flags: u8,
    pub fixed: Fixed,
    pub unscopable: u8,
    pub target: CallTarget,
    pub set_target: CallTarget,
    pub receiver: Receiver,
    pub adapter: AdapterKind,
}
#[derive(Debug)]
#[repr(C)]
pub(crate) struct Global {
    pub name: u32,
    pub key: u8,
    pub flags: u8,
    pub setter: u8,
    pub reserved: u8,
}
#[repr(C)]
struct Slice {
    data: *const c_void,
    count: u32,
    stride: u32,
}
fn slice<T>(data: &[T]) -> Slice {
    Slice {
        data: if data.is_empty() {
            std::ptr::null()
        } else {
            data.as_ptr().cast()
        },
        count: data.len() as u32,
        stride: size_of::<T>() as u32,
    }
}
#[repr(C)]
pub struct WindowPlan<'a> {
    version: u32,
    size: u32,
    strings: Slice,
    interfaces: Slice,
    members: Slice,
    globals: Slice,
    object_types: Slice,
    template_rows: Slice,
    anchors: Slice,
    borrow: PhantomData<&'a ResolvedPlan>,
}
impl ResolvedPlan {
    pub fn view(&self) -> WindowPlan<'_> {
        WindowPlan {
            version: 8,
            size: size_of::<WindowPlan>() as u32,
            strings: slice(&self.strings),
            interfaces: slice(&self.interfaces),
            members: slice(&self.members),
            globals: slice(&self.globals),
            object_types: slice(&self.objects),
            template_rows: slice(&self.template_rows),
            anchors: slice(&self.anchors),
            borrow: PhantomData,
        }
    }
}
const _: () = {
    assert!(
        size_of::<Interface>() == 32
            && align_of::<Interface>() == 4
            && offset_of!(Interface, parent) == 10
            && offset_of!(Interface, constructor) == 12
            && offset_of!(Interface, prototype_flags) == 16
            && offset_of!(Interface, template_first) == 20
            && offset_of!(Interface, prototype_count) == 28
            && offset_of!(Interface, receiver) == 30
            && offset_of!(Interface, template_policy) == 31
    );
    assert!(
        size_of::<Member>() == 24
            && align_of::<Member>() == 4
            && offset_of!(Member, callback) == 8
            && offset_of!(Member, kind) == 12
            && offset_of!(Member, unscopable) == 16
            && offset_of!(Member, receiver) == 19
            && offset_of!(Member, adapter) == 20
    );
    assert!(size_of::<Global>() == 8 && align_of::<Global>() == 4 && offset_of!(Global, key) == 4);
    assert!(size_of::<Slice>() == 16 && align_of::<Slice>() == 8 && offset_of!(Slice, count) == 8);
    assert!(
        size_of::<WindowPlan>() == 120
            && align_of::<WindowPlan>() == 8
            && offset_of!(WindowPlan, anchors) == 104
    );
};
