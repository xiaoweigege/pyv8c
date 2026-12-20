use super::*;
use crate::abi::lifecycle::*;
use crate::abi::runtime::{pyv8c_runtime_close, pyv8c_runtime_create, pyv8c_runtime_destroy};
use crate::scheduler::operations::{CancelReason, OperationState};
use std::mem::{align_of, offset_of, size_of};
#[test]
fn operation_layout_and_protocol_values_match_header() {
    assert_eq!(
        (size_of::<OperationHandle>(), align_of::<OperationHandle>()),
        (16, 8)
    );
    assert_eq!(offset_of!(OperationHandle, runtime), 0);
    assert_eq!(offset_of!(OperationHandle, id), 8);
    assert_eq!(
        (
            size_of::<OperationOptions>(),
            align_of::<OperationOptions>()
        ),
        (88, 8)
    );
    assert_eq!(
        [
            offset_of!(OperationOptions, target),
            offset_of!(OperationOptions, document),
            offset_of!(OperationOptions, deadline_ns),
            offset_of!(OperationOptions, label),
            offset_of!(OperationOptions, label_len),
            offset_of!(OperationOptions, kind),
            offset_of!(OperationOptions, flags)
        ],
        [0, 16, 56, 64, 72, 80, 84]
    );
    assert_eq!(
        (size_of::<OperationInfo>(), align_of::<OperationInfo>()),
        (96, 8)
    );
    assert_eq!(
        [
            offset_of!(OperationInfo, operation),
            offset_of!(OperationInfo, target),
            offset_of!(OperationInfo, document),
            offset_of!(OperationInfo, deadline_ns),
            offset_of!(OperationInfo, kind),
            offset_of!(OperationInfo, state),
            offset_of!(OperationInfo, reason),
            offset_of!(OperationInfo, error)
        ],
        [0, 16, 32, 72, 80, 84, 88, 92]
    );
    assert_eq!(
        (size_of::<OperationReply>(), align_of::<OperationReply>()),
        (128, 8)
    );
    assert_eq!(
        [
            offset_of!(OperationReply, info),
            offset_of!(OperationReply, data),
            offset_of!(OperationReply, data_len),
            offset_of!(OperationReply, label),
            offset_of!(OperationReply, label_len)
        ],
        [0, 96, 104, 112, 120]
    );
    assert_eq!(
        (size_of::<OperationStats>(), align_of::<OperationStats>()),
        (32, 8)
    );
    assert_eq!(
        [
            offset_of!(OperationStats, submitted),
            offset_of!(OperationStats, pending),
            offset_of!(OperationStats, terminal),
            offset_of!(OperationStats, consumed)
        ],
        [0, 8, 16, 24]
    );
    assert_eq!(
        [
            OperationKind::Embedder as u32,
            OperationKind::Resource as u32
        ],
        [1, 2]
    );
    assert_eq!(
        [
            OperationState::Pending as u32,
            OperationState::Completed as u32,
            OperationState::Failed as u32,
            OperationState::Cancelled as u32
        ],
        [0, 1, 2, 3]
    );
    assert_eq!(
        [
            CancelReason::None as u32,
            CancelReason::Explicit as u32,
            CancelReason::OwnerClosed as u32,
            CancelReason::DocumentReplaced as u32,
            CancelReason::Deadline as u32,
            CancelReason::RuntimeClosed as u32
        ],
        [0, 1, 2, 3, 4, 5]
    );
}
#[test]
fn lifecycle_hooks_and_runtime_close_end_tickets_without_late_success() {
    unsafe {
        let runtime = pyv8c_runtime_create();
        let mut browser = Handle::default();
        let mut profile = browser;
        let mut page = browser;
        assert_eq!(pyv8c_browser_create(runtime, &mut browser), 0);
        assert_eq!(pyv8c_profile_create(runtime, browser, &mut profile), 0);
        assert_eq!(pyv8c_page_create(runtime, profile, &mut page), 0);
        let mut document = DocumentToken::default();
        assert_eq!(pyv8c_page_document(runtime, page, &mut document), 0);
        let mut options = OperationOptions {
            target: page,
            document,
            deadline_ns: 0,
            label: b"load".as_ptr(),
            label_len: 4,
            kind: 2,
            flags: DOCUMENT_BOUND,
        };
        let mut pending = OperationHandle::default();
        assert_eq!(pyv8c_operation_submit(runtime, &options, &mut pending), 0);
        let mut completed = pending;
        assert_eq!(pyv8c_operation_submit(runtime, &options, &mut completed), 0);
        assert_eq!(
            pyv8c_operation_finish(runtime, completed, 0, b"old".as_ptr(), 3),
            0
        );
        assert_eq!(
            pyv8c_page_replace_document(runtime, document, &mut document),
            0
        );
        let mut reply = OperationReply::default();
        assert_eq!(pyv8c_operation_take(runtime, completed, &mut reply), 11);
        assert!(reply.data.is_null());
        assert_eq!(pyv8c_operation_take(runtime, pending, &mut reply), 0);
        assert_eq!(reply.info.reason, CancelReason::DocumentReplaced as u32);
        assert_eq!(
            std::slice::from_raw_parts(reply.label, reply.label_len),
            b"load"
        );
        pyv8c_operation_reply_free(&mut reply);
        options.document = document;
        assert_eq!(pyv8c_operation_submit(runtime, &options, &mut pending), 0);
        assert_eq!(pyv8c_operation_submit(runtime, &options, &mut completed), 0);
        assert_eq!(
            pyv8c_operation_finish(runtime, completed, 0, b"done".as_ptr(), 4),
            0
        );
        assert_eq!(pyv8c_runtime_close(runtime), 0);
        assert_eq!(pyv8c_operation_take(runtime, pending, &mut reply), 0);
        assert_eq!(reply.info.reason, CancelReason::RuntimeClosed as u32);
        pyv8c_operation_reply_free(&mut reply);
        assert_eq!(pyv8c_operation_take(runtime, completed, &mut reply), 4);
        let mut stats = OperationStats::default();
        assert_eq!(pyv8c_operation_stats(runtime, &mut stats), 0);
        assert_eq!((stats.pending, stats.terminal, stats.consumed), (0, 0, 4));
        assert_eq!(pyv8c_runtime_destroy(runtime), 0);
    }
}
#[test]
fn invalid_inputs_do_not_create_records_or_overwrite_outputs() {
    unsafe {
        let runtime = pyv8c_runtime_create();
        let sentinel = OperationHandle {
            runtime: 91,
            id: 92,
        };
        let mut operation = sentinel;
        assert_eq!(
            pyv8c_operation_submit(runtime, std::ptr::null(), &mut operation),
            1
        );
        assert_eq!(operation, sentinel);
        let mut browser = Handle::default();
        let mut profile = browser;
        let mut page = browser;
        let mut document = DocumentToken::default();
        assert_eq!(pyv8c_browser_create(runtime, &mut browser), 0);
        assert_eq!(pyv8c_profile_create(runtime, browser, &mut profile), 0);
        assert_eq!(pyv8c_page_create(runtime, profile, &mut page), 0);
        assert_eq!(pyv8c_page_document(runtime, page, &mut document), 0);
        let mut options = OperationOptions {
            target: page,
            document,
            deadline_ns: 0,
            label: b"valid".as_ptr(),
            label_len: 5,
            kind: 99,
            flags: DOCUMENT_BOUND,
        };
        assert_eq!(pyv8c_operation_submit(runtime, &options, &mut operation), 1);
        options.kind = 1;
        options.flags = 2;
        assert_eq!(pyv8c_operation_submit(runtime, &options, &mut operation), 1);
        options.flags = DOCUMENT_BOUND;
        options.label = b"\xff".as_ptr();
        options.label_len = 1;
        assert_eq!(pyv8c_operation_submit(runtime, &options, &mut operation), 1);
        options.label = std::ptr::null();
        assert_eq!(pyv8c_operation_submit(runtime, &options, &mut operation), 1);
        assert_eq!(operation, sentinel);
        let mut stats = OperationStats::default();
        assert_eq!(pyv8c_operation_stats(runtime, &mut stats), 0);
        assert_eq!(stats.submitted, 0);
        options.label_len = 0;
        assert_eq!(pyv8c_operation_submit(runtime, &options, &mut operation), 0);
        let address = runtime as usize;
        std::thread::spawn(move || {
            assert_eq!(
                pyv8c_operation_cancel(address as *mut Runtime, operation),
                3
            );
        })
        .join()
        .unwrap();
        let other = pyv8c_runtime_create();
        let mut info = OperationInfo::default();
        assert_eq!(pyv8c_operation_info(other, operation, &mut info), 5);
        assert_eq!(pyv8c_runtime_destroy(other), 0);
        let mut data = *b"copy";
        assert_eq!(
            pyv8c_operation_finish(runtime, operation, 0, data.as_ptr(), data.len()),
            0
        );
        data[0] = b'X';
        assert_eq!(&data, b"Xopy");
        let mut reply = OperationReply::default();
        assert_eq!(pyv8c_operation_take(runtime, operation, &mut reply), 0);
        assert_eq!(
            std::slice::from_raw_parts(reply.data, reply.data_len),
            b"copy"
        );
        pyv8c_operation_reply_free(&mut reply);
        assert!(reply.data.is_null());
        assert_eq!(
            pyv8c_operation_take(runtime, sentinel, std::ptr::null_mut()),
            1
        );
        assert_eq!(pyv8c_runtime_destroy(runtime), 0);
    }
}
