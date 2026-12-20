use super::{Action::*, Documents, Load, Ready, Step::*};
use crate::dom::Dom;

#[test]
fn out_of_order_responses_and_child_barrier_without_an_engine() {
    let mut dom = Dom::default();
    let doc = dom.document(1, true);
    let mut docs = Documents::default();
    let mut base = "https://example.org/".to_string();
    let html = r#"<base href=/assets/><link rel=stylesheet href=s>
    <script src=b></script><script defer src=d1></script><script defer src=d2></script>
    <script async src=a></script><iframe></iframe><img src=i>"#;
    let (load, requests) =
        Load::begin(&mut dom, doc, String::new(), &mut base, html, true, 100).unwrap();
    docs.loads.insert(1, load);
    let [style, blocking, first, second, later, image] = requests.as_slice() else {
        panic!("unexpected fetches")
    };
    assert_eq!(blocking.url, "https://example.org/assets/b");
    let receive = |docs: &mut Documents, r: &super::Fetch, status| {
        docs.loads
            .get_mut(&1)
            .unwrap()
            .receive(r.node, status, r.url.as_bytes(), b"js")
    };
    let script = |r: &super::Fetch| {
        Run(vec![
            ExecuteClassic {
                node: r.node,
                url: r.url.as_bytes().to_vec(),
                source: b"js".to_vec(),
            },
            Load(r.node),
        ])
    };
    let step = |docs: &mut Documents, dom: &mut Dom| {
        let load = docs.loads.get_mut(&1).unwrap();
        assert_eq!(load.take_turn(1), Ok(100));
        assert_eq!(load.take_turn(2), Ok(0));
        docs.step(dom, 1).unwrap()
    };
    receive(&mut docs, second, 200).unwrap();
    receive(&mut docs, blocking, 200).unwrap();
    assert_eq!(step(&mut docs, &mut dom), Wait);
    assert!(!dom.connected(first.node));
    receive(&mut docs, style, 200).unwrap();
    assert_eq!(step(&mut docs, &mut dom), Run(vec![Load(style.node)]));
    assert_eq!(step(&mut docs, &mut dom), script(blocking));
    let Run(actions) = step(&mut docs, &mut dom) else {
        panic!()
    };
    let [AttachFrame(child)] = actions[..] else {
        panic!()
    };
    docs.frame(1, child, true);
    assert_eq!(step(&mut docs, &mut dom), Run(vec![ReadyChange]));
    assert_eq!(dom.ready_state(doc).unwrap(), Ready::Interactive);
    assert_eq!(step(&mut docs, &mut dom), Wait);
    receive(&mut docs, first, 200).unwrap();
    assert_eq!(step(&mut docs, &mut dom), script(first));
    assert_eq!(step(&mut docs, &mut dom), script(second));
    assert_eq!(step(&mut docs, &mut dom), Run(vec![DocumentParsed]));
    receive(&mut docs, later, 200).unwrap();
    receive(&mut docs, image, 404).unwrap();
    assert!(receive(&mut docs, image, 200).is_err());
    assert_eq!(step(&mut docs, &mut dom), script(later));
    assert_eq!(step(&mut docs, &mut dom), Run(vec![Error(image.node)]));
    assert_eq!(step(&mut docs, &mut dom), Wait);
    docs.frame(1, child, false);
    assert_eq!(
        step(&mut docs, &mut dom),
        Finish(vec![ReadyChange, WindowLoad])
    );
    assert_eq!(dom.ready_state(doc).unwrap(), Ready::Complete);
}

#[test]
fn dynamic_order_pins_and_cancellation_without_an_engine() {
    let mut dom = Dom::default();
    let doc = dom.document(1, true);
    let owner = &super::ScriptContext {
        url: "about:blank",
        base: "https://local/",
        scripts: true,
    };
    let mut docs = Documents::default();
    let body = dom
        .query(doc, &"body".encode_utf16().collect::<Vec<_>>(), false)
        .unwrap();
    let mut insert = |ordered: bool| {
        let id = dom
            .element(doc, &"script".encode_utf16().collect::<Vec<_>>())
            .unwrap();
        if ordered {
            dom.set_script_async(id, false).unwrap();
        }
        dom.set_attr(
            id,
            &"src".encode_utf16().collect::<Vec<_>>(),
            Some(&[b'a' as u16]),
        )
        .unwrap();
        dom.append(body, id).unwrap();
        assert!(docs.prepare(&mut dom, 1, id, owner, 0).unwrap().is_some());
        assert!(docs.prepare(&mut dom, 1, id, owner, 0).unwrap().is_none());
        dom.remove(body, id).unwrap();
        id
    };
    let (first, second, free, late) = (insert(true), insert(true), insert(false), insert(false));
    dom.sweep();
    let respond = |docs: &mut Documents, node, status| {
        docs.loads
            .get_mut(&1)
            .unwrap()
            .receive(node, status, b"a", b"js")
            .unwrap()
    };
    respond(&mut docs, second, 200);
    assert_eq!(docs.step(&mut dom, 1).unwrap(), Wait);
    respond(&mut docs, free, 200);
    respond(&mut docs, first, 404);
    for id in [free, first, second] {
        let Run(actions) = docs.step(&mut dom, 1).unwrap() else {
            panic!()
        };
        assert_eq!(
            actions.last(),
            Some(&if id == first { Error(id) } else { Load(id) })
        );
    }
    assert!(dom.node(late).is_ok());
    assert_eq!(docs.end(&mut dom, 1, true, 0), Ok((false, false)));
    assert!(docs.loads.is_empty());
    assert!(
        [first, second, free, late]
            .iter()
            .all(|id| dom.node(*id).is_err())
    );
}
