use super::*;
fn text(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}
fn reply(status: u32) -> Response<'static> {
    Response {
        status,
        url: "https://final.test:8443/page",
        body: b"final",
        headers: &[],
    }
}

#[test]
fn redirects_supersession_and_replacement_need_no_engine() {
    let mut tree = Tree::default();
    let mut docs = Documents::default();
    let dom = Dom::default();
    tree.root(1);
    let old = tree.navigate(1, "https://old.test", 100).unwrap();
    let new = tree.navigate(1, "https://new.test", 100).unwrap();
    assert!(matches!(
        tree.response(&mut docs, 1, old.sequence, reply(200)),
        Err(STALE)
    ));
    assert!(tree.abort(&mut docs, 1, old.sequence).is_err());
    tree.response(&mut docs, 1, new.sequence, reply(200))
        .unwrap();
    let plan = tree.commit(&dom, 1, new.sequence, 50).unwrap();
    assert_eq!(
        plan.decision,
        Decision::Commit(Origin::Tuple("https".into(), "final.test".into(), 8443))
    );
    assert_eq!(tree.document(1).unwrap().url, "about:blank");
    tree.replace(1, new.sequence, 2).unwrap();
    assert!(tree.document(1).is_err());
    for status in [204, 205] {
        let nav = tree.navigate(2, "https://new.test/", 100).unwrap();
        assert_eq!(
            tree.response(&mut docs, 2, nav.sequence, reply(status))
                .unwrap()
                .decision,
            Decision::Keep
        );
        assert!(tree.commit(&dom, 2, nav.sequence, 50).is_err());
        assert_eq!(tree.document(2).unwrap().body, b"final");
    }
    let failed = tree.navigate(2, "https://failed.test/", 100).unwrap();
    tree.abort(&mut docs, 2, failed.sequence).unwrap();
    assert!(tree.contexts[&2].pending.is_none());
    let late = tree.navigate(2, "about:blank", 60).unwrap();
    assert!(matches!(
        tree.commit(&dom, 2, late.sequence, 60),
        Err(ErrorCode::TimedOut)
    ));
    assert!(tree.contexts[&2].pending.is_none());
}

#[test]
fn frame_identity_priority_sandbox_and_detach_without_v8() {
    let mut tree = Tree::default();
    let mut docs = Documents::default();
    let mut dom = Dom::default();
    tree.root(1);
    tree.document(1).unwrap().base = "https://owner.test/".into();
    let doc = dom.document(1, true);
    let nodes = dom
        .parse_document(
            doc,
            "<iframe src=a srcdoc=first sandbox=allow-scripts></iframe><iframe></iframe>",
        )
        .unwrap();
    dom.advance_parser(doc, 0, false).unwrap();
    let node = nodes[0];
    assert_eq!(
        tree.prepare_child_candidate(&dom, 1, node)
            .unwrap()
            .decision,
        Decision::Create(Origin::Opaque)
    );
    assert_eq!(
        tree.prepare_child_candidate(&dom, 1, nodes[1])
            .unwrap()
            .decision,
        Decision::Create(Origin::Inherit(1))
    );
    tree.attach(&dom, 1, nodes[1], 2).unwrap();
    tree.attach(&dom, 1, node, 3).unwrap();
    let retire = tree.retire_frame(node);
    assert_eq!(retire.decision, Decision::RetireFrame);
    assert_eq!(
        (retire.realm, retire.node, retire.parent, retire.top),
        (3, node, 1, 1)
    );
    assert_eq!(tree.children(1), nodes);
    let first = tree.frame(&dom, &mut docs, node, None).unwrap();
    assert_eq!(first.decision, Decision::Queue);
    assert_eq!(
        tree.frame(&dom, &mut docs, node, Some("SRC"))
            .unwrap()
            .decision,
        Decision::Ignore
    );
    dom.set_attr(node, &text("srcdoc"), Some(&text("second")))
        .unwrap();
    let second = tree.frame(&dom, &mut docs, node, Some("srcdoc")).unwrap();
    assert!(matches!(
        tree.commit(&dom, 3, first.sequence, 1),
        Err(STALE)
    ));
    assert_eq!(
        tree.commit(&dom, 3, second.sequence, 1).unwrap().decision,
        Decision::Commit(Origin::Opaque)
    );
    tree.replace(3, second.sequence, 4).unwrap();
    assert_eq!(tree.document(4).unwrap().body, b"second");
    assert!(tree.document(4).unwrap().scripts);
    let sub = dom.document(4, true);
    let nested = dom.element(sub, &text("iframe")).unwrap();
    assert!(tree.attach(&dom, 4, nested, 5).is_err());
    let nested = dom.parse_document(sub, "<iframe></iframe>").unwrap()[0];
    dom.advance_parser(sub, 0, false).unwrap();
    let child = tree.attach(&dom, 4, nested, 5).unwrap();
    assert_eq!((child.parent, child.top), (4, 1));
    let retire_order = tree.retire_children_order(1);
    let nested_pos = retire_order
        .iter()
        .position(|&(_, realm)| realm == 5)
        .unwrap();
    let owner_pos = retire_order
        .iter()
        .position(|&(_, realm)| realm == 4)
        .unwrap();
    assert!(nested_pos < owner_pos);
    assert!(tree.detach(&mut docs, 4).is_err());
    tree.detach(&mut docs, 5).unwrap();
    dom.set_attr(node, &text("srcdoc"), None).unwrap();
    let network = tree.frame(&dom, &mut docs, node, Some("srcdoc")).unwrap();
    assert_eq!(
        network.decision,
        Decision::Fetch("https://owner.test/a".into(), "https://owner.test/".into())
    );
    tree.detach(&mut docs, 4).unwrap();
    assert!(docs.frames.is_empty());
    tree.attach(&dom, 1, node, 6).unwrap();
    assert!(matches!(
        tree.response(&mut docs, 4, network.sequence, reply(200)),
        Err(STALE)
    ));
    assert_eq!(tree.lookup(node).realm, 6);
    assert_eq!(tree.child_realms(1), [6, 2]);
    tree.detach(&mut docs, 6).unwrap();
    tree.detach(&mut docs, 2).unwrap();
    tree.detach(&mut docs, 1).unwrap();
    assert!(tree.contexts.is_empty() && tree.containers.is_empty());
}
