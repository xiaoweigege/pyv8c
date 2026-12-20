use super::dispatch::Dispatch;
use super::*;
fn key(identity: u64, capture: bool) -> Key {
    Key::Function { identity, capture }
}

#[test]
fn snapshot_is_per_phase_and_once_is_removed_before_reentry() {
    let mut dom = crate::dom::Dom::default();
    let window = Target::Window(1);
    let doc = Target::Node(dom.document(1, true));
    let kind = Kind::Parsed;
    let capture = dom
        .events
        .add(window, kind.clone(), key(1, true), true)
        .unwrap();
    assert_eq!(
        dom.events
            .add(window, kind.clone(), key(1, true), false)
            .unwrap(),
        capture
    );
    let bubble = dom
        .events
        .add(window, kind.clone(), key(1, false), false)
        .unwrap();
    let target = dom
        .events
        .add(doc, kind.clone(), key(2, true), false)
        .unwrap();
    let first = dom
        .events
        .add(doc, kind.clone(), key(3, false), false)
        .unwrap();
    let removed = dom
        .events
        .add(doc, kind.clone(), key(4, false), false)
        .unwrap();
    let mut outer = Dispatch::new(&dom, 1, 0, kind.clone()).unwrap();
    let call = outer.next(&mut dom).unwrap();
    assert_eq!(
        (call.target, call.current, call.phase, call.id),
        (doc, window, 1, capture)
    );
    assert!(call.once);
    assert!(dom.events.retired.is_empty());
    let mut nested = Dispatch::new(&dom, 1, 0, kind.clone()).unwrap();
    assert_eq!(nested.next(&mut dom).unwrap().id, target);
    assert_eq!(outer.next(&mut dom).unwrap().id, target);
    assert_eq!(outer.next(&mut dom).unwrap().id, first);
    assert_eq!(
        dom.events.remove(doc, kind.clone(), key(4, false)),
        Some(removed)
    );
    let readded = dom
        .events
        .add(doc, kind.clone(), key(4, false), false)
        .unwrap();
    assert_ne!(readded, removed);
    let later = dom
        .events
        .add(window, kind.clone(), key(5, false), false)
        .unwrap();
    let call = outer.next(&mut dom).unwrap();
    assert_eq!((call.id, call.phase), (bubble, 3));
    assert_eq!(outer.next(&mut dom).unwrap().id, later);
    assert!(outer.next(&mut dom).is_none());
    dom.close_realm(1);
    assert!(nested.next(&mut dom).is_none());
    assert!(dom.events.lists.is_empty());
    let mut released = dom.events.retired;
    released.extend([capture, removed]);
    released.sort();
    assert_eq!(
        released,
        vec![capture, bubble, target, first, removed, readded, later]
    );
}
#[test]
fn node_path_is_frozen_and_handlers_live_until_removed_or_reclaimed() {
    let mut dom = crate::dom::Dom::default();
    let doc = dom.document(9, true);
    let ids = dom
        .parse_document(doc, "<div><iframe></iframe></div>")
        .unwrap();
    dom.advance_parser(doc, 0, false).unwrap();
    let frame = ids[0];
    let parent = dom.node(frame).unwrap().parent;
    dom.retain(frame).unwrap();
    let kind = Kind::Load;
    let target = Target::Node(frame);
    dom.events
        .add(Target::Window(9), kind.clone(), key(1, true), false)
        .unwrap();
    let capture = dom
        .events
        .add(Target::Node(parent), kind.clone(), key(2, true), false)
        .unwrap();
    let handler = dom
        .events
        .add(target, kind.clone(), Key::Handler, false)
        .unwrap();
    let regular = dom
        .events
        .add(target, kind.clone(), key(2, false), false)
        .unwrap();
    assert_eq!(
        dom.events
            .add(target, kind.clone(), Key::Handler, false)
            .unwrap(),
        handler
    );
    let mut d = Dispatch::new(&dom, 9, frame, kind.clone()).unwrap();
    assert_eq!(d.next(&mut dom).unwrap().id, capture);
    dom.remove(parent, frame).unwrap();
    assert_eq!(d.next(&mut dom).unwrap().id, handler);
    assert_eq!(d.next(&mut dom).unwrap().id, regular);
    assert!(d.next(&mut dom).is_none());
    dom.release(frame).unwrap();
    assert!(dom.events.get(target, kind.clone(), Key::Handler).is_none());
    let call = Dispatch::new(&dom, 9, 0, kind)
        .unwrap()
        .next(&mut dom)
        .unwrap();
    assert_eq!(
        (call.target, call.current, call.phase, call.bubbles),
        (Target::Node(doc), Target::Window(9), 2, false)
    );
}
