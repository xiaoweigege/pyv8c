use super::*;
pub(super) const HTMLELEMENT_PROTOTYPE: Group = (
    "HTMLElement",
    Prototype,
    &[
        ("onload", Attribute(LoadHandler, Some(SetLoadHandler))),
        ("onerror", Attribute(ErrorHandler, Some(SetErrorHandler))),
    ],
);
pub(super) const DOCUMENT_PROTOTYPE: Group = (
    "Document",
    Prototype,
    &[
        (
            "onreadystatechange",
            Attribute(StateHandler, Some(SetStateHandler)),
        ),
        ("defaultView", Attribute(DefaultView, None)),
    ],
);
pub(super) const DOCUMENT_INSTANCE: Group = (
    "Document",
    Instance,
    &[("location", Reference("Location", Document))],
);
pub(super) const MUTATION_OBSERVER_PROTOTYPE: Group = (
    "MutationObserver",
    Prototype,
    &[
        ("disconnect", Operation(Disconnect, 0)),
        ("observe", Operation(Observe, 1)),
        ("takeRecords", Operation(TakeRecords, 0)),
    ],
);
pub(super) const HTMLIFRAME_ELEMENT_PROTOTYPE: Group = (
    "HTMLIFrameElement",
    Prototype,
    &[
        ("contentWindow", Attribute(ContentWindow, None)),
        ("contentDocument", Attribute(ContentDocument, None)),
    ],
);
