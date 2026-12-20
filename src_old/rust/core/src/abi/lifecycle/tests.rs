use super::*;
use crate::abi::runtime::{pyv8c_runtime_close, pyv8c_runtime_create, pyv8c_runtime_destroy};
use std::mem::{align_of, offset_of, size_of};
#[test]
fn layout_and_kinds_match_shared_lifecycle_header() {
    assert_eq!((size_of::<Handle>(), align_of::<Handle>()), (16, 8));
    assert_eq!(offset_of!(Handle, runtime), 0);
    assert_eq!(offset_of!(Handle, id), 8);
    assert_eq!(
        (size_of::<DocumentToken>(), align_of::<DocumentToken>()),
        (40, 8)
    );
    assert_eq!(offset_of!(DocumentToken, document), 16);
    assert_eq!(offset_of!(DocumentToken, page), 0);
    assert_eq!(offset_of!(DocumentToken, generation), 32);
    assert_eq!(size_of::<ObjectInfo>(), 56);
    assert_eq!(align_of::<ObjectInfo>(), 8);
    assert_eq!(offset_of!(ObjectInfo, object), 0);
    assert_eq!(offset_of!(ObjectInfo, parent), 16);
    assert_eq!(offset_of!(ObjectInfo, generation), 32);
    assert_eq!(offset_of!(ObjectInfo, realm), 40);
    assert_eq!(offset_of!(ObjectInfo, kind), 48);
    assert_eq!(offset_of!(ObjectInfo, reserved), 52);
    assert_eq!(size_of::<GraphStats>(), 64);
    assert_eq!(align_of::<GraphStats>(), 8);
    assert_eq!(offset_of!(GraphStats, created), 0);
    assert_eq!(offset_of!(GraphStats, closed), 8);
    assert_eq!(offset_of!(GraphStats, live), 16);
    assert_eq!(offset_of!(GraphStats, browsers), 24);
    assert_eq!(offset_of!(GraphStats, profiles), 32);
    assert_eq!(offset_of!(GraphStats, pages), 40);
    assert_eq!(offset_of!(GraphStats, documents), 48);
    assert_eq!(offset_of!(GraphStats, realms), 56);
    use crate::runtime::lifecycle::ObjectKind;
    assert_eq!(size_of::<ObjectKind>(), 4);
    assert_eq!(
        [
            ObjectKind::Browser as u32,
            ObjectKind::Profile as u32,
            ObjectKind::Page as u32,
            ObjectKind::Document as u32
        ],
        [1, 2, 3, 4]
    );
}
#[test]
fn ffi_validates_owner_outputs_types_and_close() {
    unsafe {
        let runtime = pyv8c_runtime_create();
        let mut browser = Handle::default();
        assert_eq!(pyv8c_browser_create(runtime, std::ptr::null_mut()), 1);
        assert_eq!(pyv8c_browser_create(runtime, &mut browser), 0);
        let mut profile = Handle::default();
        assert_eq!(pyv8c_profile_create(runtime, browser, &mut profile), 0);
        let sentinel = browser;
        let mut output = sentinel;
        assert_eq!(pyv8c_page_create(runtime, browser, &mut output), 1);
        assert_eq!(output, sentinel);
        let mut page = Handle::default();
        assert_eq!(pyv8c_page_create(runtime, profile, &mut page), 0);
        let mut token = DocumentToken::default();
        assert_eq!(pyv8c_page_document(runtime, page, &mut token), 0);
        let old = token;
        assert_eq!(pyv8c_page_replace_document(runtime, old, &mut token), 0);
        assert_eq!(pyv8c_document_validate(runtime, old), 11);
        let address = runtime as usize;
        std::thread::spawn(move || {
            assert_eq!(pyv8c_document_validate(address as *mut Runtime, token), 3);
        })
        .join()
        .unwrap();
        assert_eq!(pyv8c_object_close(runtime, browser), 0);
        assert_eq!(pyv8c_document_validate(runtime, token), 4);
        assert_eq!(pyv8c_object_close(runtime, browser), 0);
        let mut stats = GraphStats::default();
        assert_eq!(pyv8c_lifecycle_stats(runtime, &mut stats), 0);
        assert_eq!(stats.live, 0);
        assert_eq!(stats.created, stats.closed);
        assert_eq!(pyv8c_runtime_close(runtime), 0);
        assert_eq!(pyv8c_lifecycle_stats(runtime, &mut stats), 0);
        assert_eq!(pyv8c_browser_create(runtime, &mut output), 4);
        assert_eq!(pyv8c_runtime_destroy(runtime), 0);
    }
}
