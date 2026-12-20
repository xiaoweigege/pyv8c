use super::*;

#[test]
fn v16_layout_matches_the_shared_windows_x64_header() {
    assert_eq!(DOM_ABI_VERSION, 16);
    assert_eq!(size_of::<Text>(), 16);
    assert_eq!(align_of::<Text>(), 8);
    assert_eq!(size_of::<Request>(), 64);
    assert_eq!(align_of::<Request>(), 8);
    assert_eq!(offset_of!(Request, target), 8);
    assert_eq!(offset_of!(Request, related), 16);
    assert_eq!(offset_of!(Request, number), 24);
    assert_eq!(offset_of!(Request, first), 32);
    assert_eq!(offset_of!(Request, second), 48);
    assert_eq!(size_of::<Reply>(), 48);
    assert_eq!(offset_of!(Reply, text), 16);
    assert_eq!(offset_of!(Reply, ids), 32);
    assert_eq!(size_of::<AbiInfo>(), 16);
}

#[test]
fn v16_enum_values_are_stable() {
    let operations = [
        (DomOperation::CreateDocument, 1),
        (DomOperation::CreateElement, 2),
        (DomOperation::RetainObject, 3),
        (DomOperation::ReleaseObject, 4),
        (DomOperation::ReadAttribute, 7),
        (DomOperation::SetAttribute, 8),
        (DomOperation::RemoveAttribute, 9),
        (DomOperation::AppendChild, 10),
        (DomOperation::RemoveChild, 11),
        (DomOperation::AdoptNode, 12),
        (DomOperation::QuerySelector, 13),
        (DomOperation::ReadDomStats, 14),
        (DomOperation::DisconnectObserver, 16),
        (DomOperation::TakeObserverRecords, 17),
        (DomOperation::CollectGarbage, 18),
        (DomOperation::DocumentUrl, 25),
        (DomOperation::ScriptAsync, 27),
        (DomOperation::SetScriptAsync, 28),
        (DomOperation::ScriptSrc, 29),
        (DomOperation::DetachNode, 31),
        (DomOperation::DeliverObservers, 34),
    ];
    for (operation, expected) in operations {
        assert_eq!(operation as u32, expected);
    }
    assert_eq!(ErrorCode::InvalidArgument as i32, 1);
    assert_eq!(ErrorCode::NotSupported as i32, 10);
    assert_eq!(ErrorCode::Panic as i32, 255);
}

#[test]
fn reject_mismatched_arguments_before_dom_access() {
    let arg = |tag, scalar| Argument {
        tag,
        scalar,
        text: Text {
            data: std::ptr::null(),
            len: 0,
        },
    };
    let valid = |id, args: &[Argument]| unsafe { decode(id, args) }.is_some();
    assert!(valid(138, &[arg(5, 1), arg(5, 2)]));
    assert!(!valid(138, &[arg(5, 1)]));
    assert!(!valid(138, &[arg(3, 1), arg(5, 2)]));
    assert!(!valid(138, &[arg(5, 1), arg(5, u64::MAX)]));
    assert!(!valid(124, &[arg(99, 0)]));
    assert!(!valid(
        137,
        &[Argument {
            tag: 2,
            scalar: 0,
            text: Text {
                data: std::ptr::null(),
                len: 1
            }
        }]
    ));
}
