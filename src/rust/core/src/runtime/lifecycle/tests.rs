use super::*;
fn page(graph: &mut ObjectGraph) -> (Handle, Handle, Handle) {
    let browser = graph.create_browser().unwrap();
    let profile = graph.create_profile(browser).unwrap();
    (browser, profile, graph.create_page(profile).unwrap())
}
#[test]
fn hierarchy_and_parent_closure_preserve_sibling_profiles() {
    let mut graph = ObjectGraph::default();
    let (browser, profile, first) = page(&mut graph);
    let sibling = graph.create_profile(browser).unwrap();
    let second = graph.create_page(sibling).unwrap();
    assert_eq!(graph.info(first).unwrap().parent, profile);
    let token = graph.current_document(first).unwrap();
    assert_eq!(graph.info(token.document).unwrap().parent, first);
    graph.bind_realm(token, 1).unwrap();
    graph.close(profile).unwrap();
    assert_eq!(graph.validate(token), Err(ErrorCode::Closed));
    graph.close(profile).unwrap();
    assert!(graph.current_document(second).is_ok());
    assert_eq!(graph.stats().realms, 0);
    graph.close(browser).unwrap();
    assert_eq!(graph.stats().live, 0);
    assert!(graph.records.is_empty());
    assert_eq!(graph.stats().created, graph.stats().closed);
    assert!(graph.create_browser().unwrap().id > second.id);
}
#[test]
fn stale_and_cross_runtime_tokens_cannot_submit_or_bind() {
    let mut graph = ObjectGraph::default();
    let (_, _, first) = page(&mut graph);
    let old = graph.current_document(first).unwrap();
    let profile = graph.info(first).unwrap().parent;
    let sibling_page = graph.create_page(profile).unwrap();
    let sibling = graph.current_document(sibling_page).unwrap();
    let forged = DocumentToken {
        document: sibling.document,
        ..old
    };
    assert_eq!(graph.validate(forged), Err(ErrorCode::StaleDocument));
    graph.bind_realm(old, 1).unwrap();
    assert_eq!(
        graph.bind_realm(sibling, 1),
        Err(ErrorCode::InvalidArgument)
    );
    let next = graph.replace_document(old).unwrap();
    assert_eq!(next.generation, 2);
    assert_ne!(old.document, next.document);
    assert_eq!(graph.validate(old), Err(ErrorCode::StaleDocument));
    assert_eq!(graph.replace_document(old), Err(ErrorCode::StaleDocument));
    assert_eq!(graph.bind_realm(old, 2), Err(ErrorCode::StaleDocument));
    assert_eq!(graph.stats().documents, 2);
    graph.bind_realm(next, 2).unwrap();
    assert_eq!(graph.bind_realm(next, 3), Err(ErrorCode::InvalidArgument));
    graph.unbind_realm(next, 2).unwrap();
    let mut other = ObjectGraph::default();
    let (_, _, foreign) = page(&mut other);
    assert_eq!(foreign.id, first.id);
    assert_eq!(
        graph.current_document(foreign),
        Err(ErrorCode::UnknownObject)
    );
    assert_eq!(graph.create_profile(first), Err(ErrorCode::InvalidArgument));
    assert_eq!(
        graph
            .info(Handle {
                runtime: first.runtime,
                id: u64::MAX
            })
            .unwrap_err(),
        ErrorCode::UnknownObject
    );
}
#[test]
fn generation_and_id_overflow_leave_the_graph_unchanged() {
    let mut graph = ObjectGraph::default();
    let (_, profile, first) = page(&mut graph);
    graph.next_id = u64::MAX - 1;
    assert_eq!(graph.create_page(profile), Err(ErrorCode::Overflow));
    assert_eq!(graph.records.len(), 4);
    assert_eq!(graph.next_id, u64::MAX - 1);
    graph.records.get_mut(&first.id).unwrap().object = Object::Page {
        document: first.id + 1,
        generation: u64::MAX,
    };
    let token = graph.current_document(first).unwrap();
    assert_eq!(graph.replace_document(token), Err(ErrorCode::Overflow));
    assert_eq!(graph.current_document(first).unwrap(), token);
}
