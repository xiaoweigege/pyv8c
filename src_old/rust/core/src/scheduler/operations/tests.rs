use super::*;
fn fixture() -> (ObjectGraph, Handle, DocumentToken, OperationStore) {
    let mut graph = ObjectGraph::default();
    let browser = graph.create_browser().unwrap();
    let profile = graph.create_profile(browser).unwrap();
    let page = graph.create_page(profile).unwrap();
    let token = graph.current_document(page).unwrap();
    (graph, browser, token, OperationStore::default())
}
fn input(token: DocumentToken, deadline_ns: u64) -> Submission {
    Submission {
        target: token.page,
        document: Some(token),
        deadline_ns,
        kind: OperationKind::Embedder,
        label: "test-evaluate".into(),
    }
}
#[test]
fn terminal_order_and_single_consumption_repeat_five_times() {
    for cancel_first in [true, false] {
        for _ in 0..5 {
            let (graph, _, token, mut store) = fixture();
            let operation = store.submit(&graph, input(token, 100), 10).unwrap();
            assert!(matches!(
                store.take(&graph, operation, 11, false),
                Err(ErrorCode::Pending)
            ));
            if cancel_first {
                store.cancel(&graph, operation, 12).unwrap();
                assert_eq!(
                    store.finish(&graph, operation, 0, b"late", 13),
                    Err(ErrorCode::AlreadySettled)
                );
            } else {
                store.finish(&graph, operation, 0, b"first", 12).unwrap();
                assert_eq!(
                    store.cancel(&graph, operation, 13),
                    Err(ErrorCode::AlreadySettled)
                );
                assert_eq!(
                    store.finish(&graph, operation, 7, b"second", 14),
                    Err(ErrorCode::AlreadySettled)
                );
            }
            let result = store.take(&graph, operation, 15, false).unwrap();
            assert_eq!(result.label, "test-evaluate");
            assert_eq!(
                result.data,
                if cancel_first {
                    b"".as_slice()
                } else {
                    b"first".as_slice()
                }
            );
            assert!(matches!(
                store.take(&graph, operation, 16, false),
                Err(ErrorCode::Closed)
            ));
            assert_eq!(store.stats().consumed, 1);
            assert!(store.records.is_empty());
        }
    }
}
#[test]
fn invalidation_cancels_pending_and_suppresses_already_completed_payload() {
    for _ in 0..5 {
        let (mut graph, browser, token, mut store) = fixture();
        let pending = store.submit(&graph, input(token, 0), 1).unwrap();
        let completed = store.submit(&graph, input(token, 0), 1).unwrap();
        let browser_scoped = store
            .submit(
                &graph,
                Submission {
                    target: browser,
                    document: None,
                    deadline_ns: 0,
                    kind: OperationKind::Resource,
                    label: "browser-work".into(),
                },
                1,
            )
            .unwrap();
        let profile_scoped = store
            .submit(
                &graph,
                Submission {
                    target: graph.info(token.page).unwrap().parent,
                    document: None,
                    deadline_ns: 0,
                    kind: OperationKind::Embedder,
                    label: "profile-work".into(),
                },
                1,
            )
            .unwrap();
        store.finish(&graph, completed, 0, b"stale", 2).unwrap();
        graph.replace_document(token).unwrap();
        assert_eq!(store.reconcile(&graph, 3), 1);
        assert_eq!(
            store.info(&graph, browser_scoped, 3).unwrap().state,
            OperationState::Pending as u32
        );
        assert_eq!(
            store.info(&graph, profile_scoped, 3).unwrap().state,
            OperationState::Pending as u32
        );
        assert_eq!(
            store.info(&graph, completed, 3).unwrap().state,
            OperationState::Completed as u32
        );
        assert!(matches!(
            store.take(&graph, completed, 3, false),
            Err(ErrorCode::StaleDocument)
        ));
        assert_eq!(
            store.take(&graph, pending, 3, false).unwrap().info.reason,
            CancelReason::DocumentReplaced as u32
        );
        let next = graph.current_document(token.page).unwrap();
        let operation = store.submit(&graph, input(next, 0), 4).unwrap();
        graph.close(browser).unwrap();
        store.reconcile(&graph, 5);
        for scoped in [browser_scoped, profile_scoped] {
            assert_eq!(
                store.take(&graph, scoped, 5, false).unwrap().info.reason,
                CancelReason::OwnerClosed as u32
            );
        }
        assert_eq!(
            store.take(&graph, operation, 5, false).unwrap().info.reason,
            CancelReason::OwnerClosed as u32
        );
        assert!(store.records.is_empty());
    }
}
#[test]
fn deadlines_and_failed_results_are_observable_without_sleep() {
    let (graph, _, token, mut store) = fixture();
    assert_eq!(
        store.submit(&graph, input(token, 10), 10),
        Err(ErrorCode::TimedOut)
    );
    let operation = store.submit(&graph, input(token, 20), 10).unwrap();
    assert_eq!(
        store.finish(&graph, operation, 0, b"late", 20),
        Err(ErrorCode::AlreadySettled)
    );
    let result = store.take(&graph, operation, 21, false).unwrap();
    assert_eq!(result.info.reason, CancelReason::Deadline as u32);
    assert_eq!(result.info.error, ErrorCode::TimedOut as i32);
    let operation = store.submit(&graph, input(token, 30), 22).unwrap();
    store.finish(&graph, operation, 42, b"failure", 23).unwrap();
    let result = store.take(&graph, operation, 24, false).unwrap();
    assert_eq!(result.info.state, OperationState::Failed as u32);
    assert_eq!(result.info.error, 42);
    assert_eq!(result.data, b"failure");
    let operation = store.submit(&graph, input(token, 30), 25).unwrap();
    store
        .finish(&graph, operation, 0, b"not delivered", 26)
        .unwrap();
    assert!(matches!(
        store.take(&graph, operation, 30, false),
        Err(ErrorCode::TimedOut)
    ));
    assert!(store.records.is_empty());
}
#[test]
fn invalid_scope_runtime_and_id_exhaustion_do_not_allocate() {
    let (graph, _, token, mut store) = fixture();
    let (foreign, _, foreign_token, _) = fixture();
    assert_eq!(
        store.submit(&graph, input(foreign_token, 0), 1),
        Err(ErrorCode::UnknownObject)
    );
    let operation = store.submit(&graph, input(token, 0), 1).unwrap();
    assert_eq!(
        store.info(&foreign, operation, 1),
        Err(ErrorCode::UnknownObject)
    );
    store.cancel(&graph, operation, 1).unwrap();
    store.take(&graph, operation, 1, false).unwrap();
    let invalid = Submission {
        target: token.document,
        ..input(token, 0)
    };
    assert_eq!(
        store.submit(&graph, invalid, 1),
        Err(ErrorCode::InvalidArgument)
    );
    store.next_id = u64::MAX;
    assert_eq!(
        store.submit(&graph, input(token, 0), 1),
        Err(ErrorCode::Overflow)
    );
    assert!(store.records.is_empty());
}

#[test]
fn equal_deadlines_survive_reschedule_and_terminal_transitions() {
    let (graph, _, token, mut store) = fixture();
    let a = store.submit(&graph, input(token, 100), 0).unwrap();
    let b = store.submit(&graph, input(token, 100), 0).unwrap();
    store.set_socket_deadline(&graph, a, 200).unwrap();
    assert_eq!(store.expire(100), 1);
    assert_eq!(store.pop_ready(), Some(b.id));
    assert_eq!(store.next_deadline(), Some(200));
    store.finish(&graph, a, 0, vec![], 101).unwrap();
    assert_eq!(store.next_deadline(), None);
    assert_eq!(store.pop_ready(), Some(a.id));
    assert_eq!(store.pop_ready(), None);
}
