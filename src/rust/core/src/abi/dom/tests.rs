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
        DomOperation::CreateDocument,
        DomOperation::CreateElement,
        DomOperation::RetainObject,
        DomOperation::ReleaseObject,
        DomOperation::ReadNodeProperty,
        DomOperation::ReadNodeName,
        DomOperation::ReadAttribute,
        DomOperation::SetAttribute,
        DomOperation::RemoveAttribute,
        DomOperation::AppendChild,
        DomOperation::RemoveChild,
        DomOperation::AdoptNode,
        DomOperation::QuerySelector,
        DomOperation::ReadDomStats,
        DomOperation::DisconnectObserver,
        DomOperation::TakeObserverRecords,
        DomOperation::CollectGarbage,
        DomOperation::TextContent,
        DomOperation::ReadyState,
        DomOperation::DocumentUrl,
        DomOperation::SetScriptText,
        DomOperation::ScriptAsync,
        DomOperation::SetScriptAsync,
        DomOperation::ScriptSrc,
        DomOperation::CurrentScript,
        DomOperation::DetachNode,
        DomOperation::DeliverObservers,
    ];
    for (index, operation) in operations.into_iter().enumerate() {
        assert_eq!(
            operation as u32,
            match index {
                14..=16 => index as u32 + 2,
                17 => 21,
                18..=25 => index as u32 + 6,
                26.. => index as u32 + 8,
                _ => index as u32 + 1,
            }
        );
    }
    let properties = [
        DomNodeProperty::NodeType,
        DomNodeProperty::OwnerDocument,
        DomNodeProperty::Parent,
        DomNodeProperty::FirstChild,
        DomNodeProperty::LastChild,
        DomNodeProperty::NextSibling,
        DomNodeProperty::PreviousSibling,
        DomNodeProperty::Realm,
        DomNodeProperty::IsConnected,
        DomNodeProperty::FirstElementChild,
        DomNodeProperty::Body,
        DomNodeProperty::Head,
    ];
    for (index, property) in properties.into_iter().enumerate() {
        assert_eq!(property as u64, index as u64);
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
