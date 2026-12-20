use super::*;
use Action::*;

fn entry(interface: &str, action: Action, member: &str) -> Capability {
    capabilities()
        .into_iter()
        .find(|e| (e.interface, e.action, e.member) == (interface, action, member))
        .unwrap()
}

fn number(cap: Capability, object: &mut Object) -> f64 {
    let Value::Number(value) = (cap.invoke)(Some(object), &[]) else {
        panic!("expected number")
    };
    value
}

#[test]
fn writable_rect_shares_storage_and_preserves_special_edges() {
    let factory = entry("DOMRect", Static, "fromRect");
    assert_eq!(factory.fields, &["x", "y", "width", "height"]);
    let Value::Object(mut rect) = (factory.invoke)(None, &[4., -0., -3., 0.]) else {
        panic!()
    };
    let left = entry("DOMRectReadOnly", Get, "left");
    assert_eq!(number(left, &mut rect), 1.);
    assert!(number(entry("DOMRectReadOnly", Get, "bottom"), &mut rect).is_sign_negative());
    let set = entry("DOMRect", Set, "width");
    (set.invoke)(Some(&mut rect), &[f64::NAN]);
    assert!(number(left, &mut rect).is_nan());
    (set.invoke)(Some(&mut rect), &[f64::INFINITY]);
    assert_eq!(
        number(entry("DOMRectReadOnly", Get, "right"), &mut rect),
        f64::INFINITY
    );
}

#[test]
fn borrowed_setter_cannot_mutate_read_only_or_unrelated_payloads() {
    let new = entry("DOMPointReadOnly", Construct, "");
    let Value::Object(mut point) = (new.invoke)(None, &[]) else {
        panic!()
    };
    let set = entry("DOMPoint", Set, "x");
    (set.invoke)(Some(&mut point), &[99.]);
    assert_eq!(number(entry("DOMPointReadOnly", Get, "x"), &mut point), 0.);
    assert_eq!(number(entry("DOMPointReadOnly", Get, "w"), &mut point), 1.);
    assert!(!point.supports("DOMRectReadOnly"));
    let read = entry("DOMRectReadOnly", Get, "x");
    assert!(matches!(
        (read.invoke)(Some(&mut point), &[]),
        Value::Undefined
    ));
}
