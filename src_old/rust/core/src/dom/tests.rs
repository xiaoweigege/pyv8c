use super::*;
fn options(flags: u64) -> Observation {
    Observation {
        flags,
        filter: None,
    }
}
fn text(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}
#[test]
fn collection_pins_are_independent_and_stale_ids_do_not_release_nodes() {
    let mut dom = Dom::default();
    let doc = dom.document(1, true);
    let root = dom.element(doc, &text("div")).unwrap();
    dom.retain(root).unwrap();
    let detached = dom.document(1, false);
    let crate::WebResult::Native(implementation) = dom
        .same_object(detached, objects::View::Implementation)
        .unwrap()
    else {
        panic!()
    };
    dom.retain_object(implementation).unwrap();
    dom.sweep();
    assert!(dom.node(detached).is_err());
    assert_eq!(dom.implementation_realm(implementation), Ok(1));
    dom.release_object(implementation).unwrap();
    assert!(dom.retain_object(implementation).is_err());
    let crate::WebResult::Native(id) = dom.live_children(root, true).unwrap() else {
        panic!()
    };
    dom.retain_object(id).unwrap();
    dom.close_realm(1);
    dom.release_object(id).unwrap();
    assert!(dom.release_object(id).is_err());
    assert!(dom.retain_object(id).is_err());
    assert!(dom.node(root).is_ok());
    dom.release(root).unwrap();
    assert_eq!(dom.stats()[2], 0);
}
#[test]
fn closing_one_realm_preserves_other_realms_and_explicit_references() {
    let mut dom = Dom::default();
    let first = dom.document(1, true);
    let second = dom.document(2, true);
    dom.retain(first).unwrap();
    dom.close_realm(1);
    assert!(dom.node(first).is_ok());
    assert!(dom.node(second).is_ok());
    dom.release(first).unwrap();
    assert!(dom.node(first).is_err());
    assert!(dom.node(second).is_ok());
    dom.close_realm(1);
    dom.close_realm(2);
    assert_eq!(dom.stats(), [8, 8, 0]);
}
#[test]
fn move_adopt_and_mutation_order() {
    let mut dom = Dom::default();
    let doc = dom.document(1, true);
    let other = dom.document(2, true);
    let body = dom.query(doc, &text("body"), false).unwrap();
    let a = dom.element(doc, &text("DIV")).unwrap();
    let b = dom.element(doc, &text("div")).unwrap();
    dom.retain(a).unwrap();
    dom.append(body, a).unwrap();
    dom.append(body, b).unwrap();
    dom.observe(1, body, options(1), 1, 1, 1).unwrap();
    dom.append(body, a).unwrap();
    assert_eq!(dom.nodes[&body].children, vec![b, a]);
    assert_eq!(dom.observers[&1].pending[0].nodes, [body, 0, a, 0, b]);
    assert_eq!(dom.observers[&1].pending[1].nodes, [body, a, 0, b, 0]);
    dom.adopt(other, a).unwrap();
    assert_eq!(
        (
            dom.nodes[&a].parent,
            dom.nodes[&a].document,
            dom.nodes[&a].realm
        ),
        (0, other, 1)
    );
    assert_eq!(dom.append(a, a), Err(HIERARCHY));
    assert!(dom.detach(b).unwrap());
    assert!(!dom.detach(b).unwrap());
    assert_eq!(dom.observers[&1].pending.len(), 4);
    assert_eq!(dom.remove(body, b), Err(NOT_FOUND));
}
#[test]
fn detached_subtrees_and_old_documents_are_collected_only_without_references() {
    let mut dom = Dom::default();
    let doc = dom.document(1, true);
    let a = dom.element(doc, &text("div")).unwrap();
    let b = dom.element(doc, &text("div")).unwrap();
    dom.retain(b).unwrap();
    dom.append(a, b).unwrap();
    dom.document(1, true);
    dom.sweep();
    assert!(dom.nodes.contains_key(&doc) && dom.nodes.contains_key(&a));
    dom.retain(b).unwrap();
    dom.release(b).unwrap();
    assert!(dom.nodes.contains_key(&doc) && dom.nodes.contains_key(&a));
    dom.release(b).unwrap();
    assert!(!dom.nodes.contains_key(&doc) && !dom.nodes.contains_key(&a));
    assert!(dom.node(b).is_err());
    dom.clear();
    assert_eq!(dom.stats()[0], dom.stats()[1]);
}
#[test]
fn attributes_preserve_utf16_and_query_tracks_tree_order() {
    let mut dom = Dom::default();
    let doc = dom.document(1, true);
    let body = dom.query(doc, &text("body"), false).unwrap();
    let node = dom.element(doc, &text("div")).unwrap();
    dom.set_attr(node, &text("ID"), Some(&text("sample")))
        .unwrap();
    dom.set_attr(node, &text("data-value"), Some(&[0xd800, 0, 0xdc00]))
        .unwrap();
    assert_eq!(
        dom.attr(node, &text("data-value")).unwrap(),
        Some(vec![0xd800, 0, 0xdc00])
    );
    dom.append(body, node).unwrap();
    assert_eq!(dom.query(doc, &text("sample"), true).unwrap(), node);
    dom.remove(body, node).unwrap();
    assert_eq!(dom.query(doc, &text("sample"), true).unwrap(), 0);
}

#[test]
fn parser_replacement_and_collection_remove_stale_edges() {
    let mut dom = Dom::default();
    let doc = dom.document(1, true);
    let root = dom.nodes[&doc].children[0];
    dom.retain(root).unwrap();
    dom.observe(5, root, options(1), 1, 1, 1).unwrap();
    dom.parse_document(doc, "<body>text<div></div><span></span></body>")
        .unwrap();
    assert_eq!(dom.node(root).unwrap().parent, 0);
    dom.release(root).unwrap();
    assert!(dom.observers[&5].targets.is_empty());
    dom.advance_parser(doc, 0, false).unwrap();
    let body = dom.document_child(doc, "body").unwrap();
    let children = dom.nodes[&body].children.clone();
    dom.append(body, children[1]).unwrap();
    for (index, id) in dom.nodes[&body].children.iter().enumerate() {
        assert_eq!(dom.nodes[id].index, index);
    }
    dom.observe(6, body, options(1), 1, 1, 1).unwrap();
    let removed = children[1];
    dom.remove(body, removed).unwrap();
    dom.sweep();
    assert!(dom.node(removed).is_ok());
    dom.disconnect(6);
    assert!(dom.node(removed).is_err());
}

#[test]
fn observer_registration_is_atomic_and_retry_keeps_records() {
    let mut dom = Dom::default();
    let doc = dom.document(1, true);
    let root = dom.nodes[&doc].children[0];
    assert!(dom.observe(7, root, options(1), 1, 99, 2).is_err());
    assert!(dom.observers.is_empty());
    dom.observe(7, root, options(2), 1, 1, 3).unwrap();
    assert!(dom.observe(7, root, options(1), 1, 1, 4).is_err());
    dom.set_attr(root, &text("dir"), Some(&text("rtl")))
        .unwrap();
    assert_eq!(dom.schedule_observers(), [1, 3]);
    assert!(dom.schedule_observers().is_empty());
    dom.queued_agents.remove(&3);
    assert_eq!(dom.schedule_observers(), [1, 3]);
    assert_eq!(dom.deliver_observers(3), [7]);
    assert_eq!(dom.pop(7).unwrap().nodes[0], root);
    dom.document(2, true);
    dom.observe(8, root, options(2), 2, 1, 3).unwrap();
    dom.observe(9, root, options(2), 1, 2, 4).unwrap();
    assert_eq!(dom.retire_observers(2), [8, 9]);
    assert!(dom.retire_observers(2).is_empty());
    assert!(dom.observers.contains_key(&7));
}
