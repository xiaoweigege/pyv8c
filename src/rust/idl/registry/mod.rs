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
pub const OBSERVER_OPTIONS: &[(&str, u64)] = &[
    ("attributeOldValue", 8),
    ("attributes", 2),
    ("childList", 1),
    ("subtree", 4),
];
pub const EVENT_OPTIONS: &[&str] = &["bubbles", "cancelable", "composed"];
pub const CONSTRUCTORS: &[(&str, BindingOp)] = &[
    ("Node", IllegalConstructor),
    ("Element", IllegalConstructor),
    ("HTMLElement", IllegalConstructor),
    ("HTMLDivElement", IllegalConstructor),
    ("Document", Unsupported),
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
    dom::NODE_PROTOTYPE,
    dom::ELEMENT_PROTOTYPE,
    dom::HTMLELEMENT_PROTOTYPE,
    dom::DOCUMENT_PROTOTYPE,
    dom::DOCUMENT_INSTANCE,
    dom::MUTATION_OBSERVER_PROTOTYPE,
    window::WINDOW_INSTANCE,
    dom::HTMLSCRIPT_ELEMENT_PROTOTYPE,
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
