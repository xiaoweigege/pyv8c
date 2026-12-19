use super::*;
pub(super) const NODE_PROTOTYPE: Group = (
    "Node",
    Prototype,
    &[
        ("firstChild", Attribute(FirstChild, None)),
        ("textContent", Attribute(TextContent, None)),
        ("isConnected", Attribute(IsConnected, None)),
        ("lastChild", Attribute(LastChild, None)),
        ("nextSibling", Attribute(NextSibling, None)),
        ("nodeName", Attribute(NodeName, None)),
        ("nodeType", Attribute(NodeType, None)),
        ("ownerDocument", Attribute(OwnerDocument, None)),
        ("parentNode", Attribute(Parent, None)),
        ("previousSibling", Attribute(PreviousSibling, None)),
    ],
);
pub(super) const ELEMENT_PROTOTYPE: Group = (
    "Element",
    Prototype,
    &[
        ("localName", Attribute(LocalName, None)),
        ("tagName", Attribute(NodeName, None)),
    ],
);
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
        ("body", Attribute(Body, None)),
        ("URL", Attribute(DocumentUrl, None)),
        ("currentScript", Attribute(CurrentScript, None)),
        ("documentURI", Attribute(DocumentUrl, None)),
        (
            "onreadystatechange",
            Attribute(StateHandler, Some(SetStateHandler)),
        ),
        ("readyState", Attribute(ReadyState, None)),
        ("documentElement", Attribute(DocumentElement, None)),
        ("head", Attribute(Head, None)),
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
pub(super) const HTMLSCRIPT_ELEMENT_PROTOTYPE: Group = (
    "HTMLScriptElement",
    Prototype,
    &[
        ("src", Attribute(ScriptSrc, Some(SetScriptSrc))),
        ("text", Attribute(TextContent, Some(SetScriptText))),
        ("textContent", Attribute(TextContent, Some(SetScriptText))),
        ("innerText", Attribute(TextContent, Some(SetScriptText))),
        ("async", Attribute(ScriptAsync, Some(SetScriptAsync))),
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
