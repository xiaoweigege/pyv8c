//! Trusted Window registry. IDs are append-only, unrelated to DomOperation.
//! Keep removed slots reserved; the build locks the released prefix.
use BindingOp::*;
use Site::*;
use Target::*;

mod result;
pub use result::WebType as ResultKind;
mod operations;
pub use operations::*;
mod dom;
mod events;
mod window;
// Global names and setter presence, in ABI order (independent of installation order).
pub const GLOBALS: &[(&str, bool)] = &[
    ("window", false),
    ("self", true),
    ("document", false),
    ("parent", true),
    ("top", false),
    ("frames", true),
    ("length", true),
    ("opener", true),
    ("frameElement", false),
    ("closed", false),
];
pub const ANCHORS: &[&str] = &[
    "EventTarget",
    "WindowProperties",
    "Window",
    "Location",
    "HTMLElement",
    "Event",
    "Text",
    "HTMLDivElement",
    "Node",
    "Document",
    "Element",
    "HTMLScriptElement",
    "HTMLIFrameElement",
];
pub const OVERRIDABLE: &[BindingOp] = &[DocumentTitle, SetDocumentTitle];
pub const RETIRED: &[BindingOp] = &[Realm];
pub const HOST_ABI_VERSION: &str = "runtime.abi_version";
// Web IDL dictionary order is observable. Masks carry value and presence separately.
#[derive(Debug)]
pub enum Conversion {
    Boolean,
    Strings,
    Enumeration,
    String,
    NullableObject,
    Unsupported,
}
type Field = (&'static str, Conversion, u64, u64);
pub const DICTIONARIES: &[(&str, &[Field])] = &[
    (
        "ObserverOptions",
        &[
            ("attributeFilter", Conversion::Strings, 0, 32),
            ("attributeOldValue", Conversion::Boolean, 8, 0),
            ("attributes", Conversion::Boolean, 2, 16),
            ("childList", Conversion::Boolean, 1, 0),
            ("subtree", Conversion::Boolean, 4, 0),
        ],
    ),
    (
        "ListenerOptions",
        &[
            ("capture", Conversion::Boolean, 1, 0),
            ("once", Conversion::Boolean, 2, 0),
        ],
    ),
    (
        "EventOptions",
        &[
            ("bubbles", Conversion::Boolean, 1, 0),
            ("cancelable", Conversion::Boolean, 2, 0),
            ("composed", Conversion::Boolean, 4, 0),
        ],
    ),
    (
        "RequestOptions",
        &[
            ("body", Conversion::Unsupported, 0, 2),
            ("credentials", Conversion::Enumeration, 0, 0),
            ("headers", Conversion::Unsupported, 0, 2),
            ("method", Conversion::String, 0, 1),
            ("mode", Conversion::Unsupported, 0, 2),
            ("redirect", Conversion::Unsupported, 0, 2),
            ("signal", Conversion::NullableObject, 0, 0),
        ],
    ),
];
pub const BODY_READERS: &[(BindingOp, &str)] = &[(ResponseText, "Text"), (ResponseJson, "Json")];
pub const CONSTRUCTORS: &[(&str, BindingOp)] = &[
    ("Node", IllegalConstructor),
    ("Element", IllegalConstructor),
    ("HTMLElement", IllegalConstructor),
    ("HTMLDivElement", IllegalConstructor),
    ("Document", Unsupported),
    ("Comment", CommentConstructor),
    ("AbortController", ControllerConstructor),
    ("AbortSignal", IllegalConstructor),
    ("Event", EventConstructor),
    ("PromiseRejectionEvent", RejectionConstructor),
    ("MutationObserver", ObserverConstructor),
    ("Window", IllegalConstructor),
];
#[derive(Clone, Copy, Debug)]
pub enum Site {
    Prototype,
    Instance,
}
#[derive(Clone, Copy, Debug)]
pub enum Target {
    Attribute(BindingOp, Option<BindingOp>),
    Operation(BindingOp, u32),
    Reference(&'static str, ReferenceKind),
}
#[derive(Clone, Copy, Debug)]
#[repr(u8)]
pub enum ReferenceKind {
    Ordinary = 10,
    Document = 11,
    Replaceable = 12,
}
use ReferenceKind::*;
pub type Group = (&'static str, Site, &'static [(&'static str, Target)]);
pub const MEMBERS: &[Group] = &[
    window::PERFORMANCE_PROTOTYPE,
    events::EVENT_TARGET_PROTOTYPE,
    dom::HTMLELEMENT_PROTOTYPE,
    dom::DOCUMENT_PROTOTYPE,
    dom::DOCUMENT_INSTANCE,
    dom::MUTATION_OBSERVER_PROTOTYPE,
    window::WINDOW_INSTANCE,
    dom::HTMLIFRAME_ELEMENT_PROTOTYPE,
    events::PROMISE_REJECTION_EVENT_PROTOTYPE,
    window::RESPONSE_PROTOTYPE,
    window::CONTROLLER,
    window::SIGNAL,
    events::EVENT_PROTOTYPE,
    events::EVENT_INSTANCE,
    window::NAVIGATOR_PROTOTYPE,
    window::SCREEN_PROTOTYPE,
];
