//! Sole mirror of host_abi.h; no V8, core Runtime pointer or Python objects.
use crate::handle::{BrowserHost, HostOperation, PageHost, Queue};
use std::ffi::{c_char, c_void};
#[repr(C)]
#[derive(Default)]
pub struct Reply {
    pub status: i32,
    pub storage: u32,
    pub object: u64,
    pub data: *mut u8,
    pub size: usize,
}
#[repr(C)]
pub struct ExtensionEntry {
    pub json: *const c_char,
    pub frame_json: *const c_char,
    pub callback: Option<Extension>,
    pub data: *mut c_void,
    pub id: u32,
}
#[repr(C)]
pub struct ExtensionResult {
    pub data: *const u8,
    pub size: usize,
    pub release: unsafe extern "C" fn(*const u8, usize),
}
const _: () =
    assert!(size_of::<ExtensionEntry>() == 40 && std::mem::offset_of!(ExtensionEntry, id) == 32);
const _: () = assert!(
    size_of::<ExtensionResult>() == 24 && std::mem::offset_of!(ExtensionResult, release) == 16
);
pub type Extension =
    unsafe extern "C" fn(*mut c_void, *const u8, usize, *mut ExtensionResult) -> i32;
pub type ConfigSink = unsafe extern "C" fn(*mut c_void, u32, *const c_char, *const c_char);
#[link(name = "pyv8c_runtime")]
unsafe extern "C" {
    pub fn nr_host_abi_version() -> u32;
    pub fn nr_initialize(directory: *const c_char) -> i32;
    pub fn nr_shutdown() -> i32;
    pub fn nr_config_load(
        path: *const c_char,
        defaults: *const c_char,
        patch: *const c_char,
        config: *mut *mut c_void,
        out: *mut Reply,
    ) -> i32;
    pub fn nr_config_destroy(config: *mut c_void);
    pub fn nr_config_member(
        config: *const c_void,
        action: *const c_char,
        name: *const c_char,
        out: *mut Reply,
    ) -> i32;
    pub fn nr_config_environment(
        config: *const c_void,
        patch: *const c_char,
        data: *mut c_void,
        emit: ConfigSink,
        out: *mut Reply,
    ) -> i32;
    pub fn nr_config_fixed(
        config: *const c_void,
        payload: *const c_char,
        data: *mut c_void,
        emit: ConfigSink,
        out: *mut Reply,
    ) -> i32;
    pub fn nr_browser_create(config: *const c_void, out: *mut *mut BrowserHost) -> i32;
    pub fn nr_browser_close(host: *mut BrowserHost) -> i32;
    pub fn nr_page_close(host: *mut BrowserHost, profile: u64, group: *mut PageHost) -> i32;
    pub fn nr_page_destroy(group: *mut PageHost);
    pub fn nr_browser_destroy(host: *mut BrowserHost);
    pub fn nr_profile_create(
        host: *mut BrowserHost,
        ua: *const std::ffi::c_char,
        languages: *const std::ffi::c_char,
        out: *mut Reply,
    ) -> i32;
    pub fn nr_profile_diagnostics(
        host: *mut BrowserHost,
        profile: u64,
        reset: bool,
        out: *mut Reply,
    ) -> i32;
    pub fn nr_page_create(
        host: *mut BrowserHost,
        profile: u64,
        entries: *const ExtensionEntry,
        count: usize,
        group: *mut *mut PageHost,
        out: *mut Reply,
    ) -> i32;
    pub fn nr_profile_close(host: *mut BrowserHost, object: u64) -> i32;
    pub fn nr_navigation_submit(
        group: *mut PageHost,
        page: u64,
        url: *const c_char,
        timeout: u64,
        out: *mut *mut HostOperation,
    ) -> i32;
    pub fn nr_document_replace(group: *mut PageHost, page: u64, out: *mut Reply) -> i32;
    pub fn nr_request(
        group: *mut PageHost,
        page: u64,
        input: *const crate::network::View,
        timeout: u64,
        out: *mut *mut HostOperation,
    ) -> i32;
    pub fn nr_evaluate(
        group: *mut PageHost,
        page: u64,
        source: *const c_char,
        timeout: u64,
        out: *mut *mut HostOperation,
    ) -> i32;
    pub fn nr_operation_wait(operation: *mut HostOperation, timeout: u64, out: *mut Reply) -> i32;
    pub fn nr_operation_trace_timeout(operation: *mut HostOperation);
    pub fn nr_operation_cancel(operation: *mut HostOperation) -> i32;
    pub fn nr_operation_destroy(operation: *mut HostOperation);
    pub fn nr_completion_create(out: *mut *mut Queue) -> i32;
    pub fn nr_operation_subscribe(
        operation: *mut HostOperation,
        queue: *mut Queue,
        key: u64,
    ) -> i32;
    pub fn nr_completion_wait(queue: *mut Queue, key: *mut u64) -> i32;
    pub fn nr_completion_close(queue: *mut Queue);
    pub fn nr_completion_destroy(queue: *mut Queue);
    pub fn nr_reply_free(reply: *mut Reply);
}
const _: () = {
    assert!(std::mem::size_of::<Reply>() == 32);
    assert!(std::mem::align_of::<Reply>() == 8);
    assert!(std::mem::offset_of!(Reply, data) == 16);
    assert!(std::mem::offset_of!(Reply, size) == 24);
};
