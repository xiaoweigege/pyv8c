use super::*;
use std::mem::{align_of, offset_of, size_of};
#[test]
fn resource_layout_and_input_validation_match_shared_header() {
    unsafe {
        assert_eq!(pyv8c_resource_abi_version(), 11);
        assert_eq!(size_of::<HttpOptions>(), 48);
        assert_eq!(
            [
                offset_of!(HttpOptions, proxy),
                offset_of!(HttpOptions, ca_pem),
                offset_of!(HttpOptions, max_body),
                offset_of!(HttpOptions, chrome_major),
                offset_of!(HttpOptions, reserved)
            ],
            [0, 16, 32, 40, 44]
        );
        assert_eq!((size_of::<ByteView>(), align_of::<ByteView>()), (16, 8));
        assert_eq!(size_of::<HeaderView>(), 32);
        assert_eq!(size_of::<ResourceRequestView>(), 112);
        assert_eq!(
            [
                offset_of!(ResourceRequestView, url),
                offset_of!(ResourceRequestView, method),
                offset_of!(ResourceRequestView, headers),
                offset_of!(ResourceRequestView, headers_len),
                offset_of!(ResourceRequestView, body),
                offset_of!(ResourceRequestView, initiator),
                offset_of!(ResourceRequestView, redirect),
                offset_of!(ResourceRequestView, credentials),
                offset_of!(ResourceRequestView, mode)
            ],
            [0, 16, 32, 40, 48, 64, 80, 84, 88]
        );
        assert_eq!(size_of::<ResourceProviderCallbacks>(), 40);
        assert_eq!(
            [
                offset_of!(ResourceProviderCallbacks, context),
                offset_of!(ResourceProviderCallbacks, start),
                offset_of!(ResourceProviderCallbacks, cancel),
                offset_of!(ResourceProviderCallbacks, release),
                offset_of!(ResourceProviderCallbacks, close)
            ],
            [0, 8, 16, 24, 32]
        );
        assert_eq!(size_of::<ResourceLoadReply>(), 32);
        assert_eq!(offset_of!(ResourceLoadReply, dispatch), 16);
        assert_eq!(size_of::<ResourceStats>(), 56);
        assert_eq!(
            [
                offset_of!(ResourceStats, started),
                offset_of!(ResourceStats, active),
                offset_of!(ResourceStats, completed),
                offset_of!(ResourceStats, cancelled),
                offset_of!(ResourceStats, start_failures),
                offset_of!(ResourceStats, cleanup_failures),
                offset_of!(ResourceStats, last_error),
                offset_of!(ResourceStats, reserved)
            ],
            [0, 8, 16, 24, 32, 40, 48, 52]
        );
        let mut request = ResourceRequestView {
            url: ByteView::new(b"local:resource"),
            method: ByteView::new(b"GET"),
            headers: std::ptr::null(),
            headers_len: 0,
            body: ByteView::new(&[]),
            initiator: ByteView::new(&[]),
            redirect: 0,
            credentials: 0,
            mode: 0,
            hook_id: 0,
            hook: None,
        };
        assert!(snapshot(&request).is_ok());
        request.mode = 99;
        assert!(snapshot(&request).is_err());
        request.mode = 0;
        request.method = ByteView::new(b"GET\r\n");
        assert!(snapshot(&request).is_err());
        request.method = ByteView::new(b"GET");
        request.headers_len = 1;
        assert!(snapshot(&request).is_err());
        request.headers_len = 0;
        request.url = ByteView::new(&[255]);
        assert!(snapshot(&request).is_err());
        let runtime = crate::abi::runtime::pyv8c_runtime_create();
        let callbacks = ResourceProviderCallbacks {
            context: std::ptr::null_mut(),
            start: None,
            cancel: None,
            release: None,
            close: None,
        };
        assert_eq!(pyv8c_resource_provider_install(runtime, &callbacks), 1);
        assert_eq!(crate::abi::runtime::pyv8c_runtime_destroy(runtime), 0);
    }
}
