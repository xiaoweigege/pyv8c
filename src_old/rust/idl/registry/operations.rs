include!("../../core/src/dom/web_api/members.rs");

macro_rules! member_setter {
    () => {
        None
    };
    ($op:ident, $kind:ident) => {
        Some((BindingOp::$op, Signature(&[Parameter::$kind])))
    };
}

macro_rules! emit_members {
    ([$($ops:tt)*] [$($methods:tt)*] [$($props:tt)*] $bodies:tt
        {$($rest:tt)*} {$($other:tt)*}) => {
        operations! { $($ops)* $($rest)* ; $($methods)* $($other)* }
        const DOMAIN_PROPERTIES: &[Property] = &[$($props)*];
    };
}
macro_rules! operations {
    ($($name:ident $(= $id:literal)? $adapter:ident),* $(,)? ;
        $( $method:ident $(= $mid:literal)? $adapter_kind:ident [$($interface:literal),*] $key_name:literal ($($arg:expr),*) -> $result:ident => $access:ident ),* $(,)?
    ) => {
        #[repr(u16)]
        #[derive(Clone,Copy,Debug,PartialEq,Eq)]
        pub enum BindingOp { $($name $(= $id)?,)* $($method $(= $mid)?,)* }
        #[derive(Clone,Copy,Debug,PartialEq,Eq)]
        pub enum OperationAdapter { Unused, Event, Timer, Performance, Document, Frame, Element, Observer, Resource }
        pub const OPS:&[(BindingOp,OperationAdapter)] = &[$((BindingOp::$name,OperationAdapter::$adapter),)* $((BindingOp::$method,OperationAdapter::$adapter_kind),)*];
        pub const METHODS: &[Method] = &[$(Method {
            op:BindingOp::$method, owners:&[$($interface),*], name:$key_name,
            args:Signature(&[$($arg),*]), result:ResultKind::$result, access:Access::$access,
        }),*];
    };
}
use super::ResultKind;
#[derive(Debug)]
pub enum Parameter {
    UnsignedLong,
    String,
    NullToEmptyString,
    Boolean,
    Node,
    NullableNode,
    OptionalBoolean,
    OptionalString,
    VariadicStrings,
    BooleanDictionary(&'static str, bool),
}
#[derive(Debug)]
pub struct Signature(pub &'static [Parameter]);
impl Signature {
    pub fn arity(&self) -> u32 {
        let n = self
            .0
            .iter()
            .take_while(|p| {
                !matches!(
                    p,
                    Parameter::VariadicStrings
                        | Parameter::OptionalBoolean
                        | Parameter::OptionalString
                        | Parameter::BooleanDictionary(..)
                )
            })
            .count();
        assert!(self.0[n..].iter().all(|p| matches!(
            p,
            Parameter::VariadicStrings
                | Parameter::OptionalBoolean
                | Parameter::OptionalString
                | Parameter::BooleanDictionary(..)
        )));
        n as u32
    }
}
// The member names are Web IDL values; the variants are the resource ABI tags.
pub const REQUEST_CREDENTIALS: &[(&str, &str)] = &[
    ("same-origin", "Fetch"),
    ("include", "FetchInclude"),
    ("omit", "FetchOmit"),
];
pub struct Method {
    pub op: BindingOp,
    pub owners: &'static [&'static str],
    pub name: &'static str,
    pub args: Signature,
    pub result: ResultKind,
    pub access: Access,
}
pub enum Access {
    Read,
    Write,
}
web_members! { {
    IllegalConstructor = 0 Unused,
    Unsupported = 1 Unused,
    Realm = 37 Unused, // Reserved: no Window binding.
    DocumentElement = 39 Element,
    Body = 46 Element,
    Head = 47 Element,
    DocumentUrl = 61 Element,
    ReadyState = 62 Element,
    CurrentScript = 73 Element,
    GetTitle = 117 Element,
    SetTitle = 118 Element,
    GetLang = 119 Element,
    SetLang = 120 Element,
    Implementation = 48 Element,
    ObserverConstructor = 50 Unused,
    Observe = 51 Observer,
    Disconnect = 52 Observer,
    TakeRecords = 53 Observer,
    DefaultView = 54 Document,
    ContentWindow = 55 Frame,
    ContentDocument = 56 Frame,
    FrameSrc = 57 Element,
    SetFrameSrc = 58 Element,
    FrameSrcdoc = 59 Element,
    SetFrameSrcdoc = 60 Element,
    LoadHandler = 64 Event,
    SetLoadHandler = 65 Event,
    AddListener = 66 Event,
    RemoveListener = 67 Event,
    EventTrusted = 68 Event,
    StateHandler = 69 Event,
    SetStateHandler = 70 Event,
    ErrorHandler = 71 Event,
    SetErrorHandler = 72 Event,
    ScriptSrc = 74 Element,
    SetScriptSrc = 75 Element,
    ScriptAsync = 76 Element,
    SetScriptAsync = 77 Element,
    SetScriptText = 78 Element,
    ScriptType = 79 Element,
    SetScriptType = 80 Element,
    ScriptNoModule = 81 Element,
    SetScriptNoModule = 82 Element,
    EventConstructor = 83 Unused,
    DispatchEvent = 84 Event,
    QueueMicrotask = 85 Event,
    EventType = 86 Event,
    EventTargetValue = 87 Event,
    EventCurrent = 88 Event,
    EventPhase = 89 Event,
    EventBubbles = 90 Event,
    EventCancelable = 91 Event,
    EventDefault = 92 Event,
    PreventDefault = 93 Event,
    EventComposed = 94 Event,
    SetTimeout = 95 Timer,
    SetInterval = 96 Timer,
    ClearTimer = 97 Timer,
    ClockNow = 98 Performance,
    TimeOrigin = 99 Performance,
    RejectionConstructor = 100 Unused,
    RejectionPromise = 101 Event,
    RejectionReason = 102 Event,
    UnhandledHandler = 103 Event,
    SetUnhandledHandler = 104 Event,
    HandledHandler = 105 Event,
    SetHandledHandler = 106 Event,
    Fetch = 107 Resource,
    ResponseText = 110 Resource,
    ResponseJson = 159 Resource,
    ControllerConstructor = 111 Unused,
    ControllerSignal = 112 Resource,
    ControllerAbort = 113 Resource,
    SignalAborted = 114 Resource,
    SignalReason = 115 Resource,
    DocumentDir = 121 Element,
    SetDocumentDir = 122 Element,
    ChildElementCount = 128 Element,
    FirstElementChild = 129 Element,
    LastElementChild = 130 Element,
    PreviousElementSibling = 131 Element,
    NextElementSibling = 132 Element,
    ChildNodes = 140 Element,
    Children = 141 Element,
    CollectionLength = 142 Element,
    ClassList = 145 Element,
    SetClassList = 146 Element,
    TokenLength = 147 Element,
    TokenValue = 148 Element,
    SetTokenValue = 149 Element,
    DocumentTitle = 157 Element,
    SetDocumentTitle = 158 Element,
    DocumentUri = 160 Element,
    ScriptText = 162 Element,
    ScriptTextContent = 163 Element,
    SetScriptTextContent = 164 Element,
    ScriptInnerText = 165 Element,
    SetScriptInnerText = 166 Element,
} {
    CreateHTMLDocument = 49 Element ["DOMImplementation"] "createHTMLDocument" (Parameter::OptionalString) -> Node => Read,
    CreateElement = 2 Element ["Document"] "createElement" (Parameter::String) -> Node => Read,
    GetElementById = 23 Element ["Document"] "getElementById" (Parameter::String) -> Node => Read,
    QuerySelector = 13 Element ["Element", "Document"] "querySelector" (Parameter::String) -> Node => Read,
    TokenItem = 150 Element ["DOMTokenList"] "item" (Parameter::UnsignedLong) -> NullableString => Read,
    TokenContains = 151 Element ["DOMTokenList"] "contains" (Parameter::String) -> Boolean => Read,
    TokenAdd = 152 Element ["DOMTokenList"] "add" (Parameter::VariadicStrings) -> Void => Write,
    TokenRemove = 153 Element ["DOMTokenList"] "remove" (Parameter::VariadicStrings) -> Void => Write,
    TokenToggle = 154 Element ["DOMTokenList"] "toggle" (Parameter::String, Parameter::OptionalBoolean) -> Boolean => Write,
    TokenReplace = 155 Element ["DOMTokenList"] "replace" (Parameter::String,Parameter::String) -> Boolean => Write,
    TokenString = 156 Element ["DOMTokenList"] "toString" () -> String => Read,
    AppendChild = 10 Element ["Node"] "appendChild" (Parameter::Node) -> Node => Write,
    RemoveChild = 11 Element ["Node"] "removeChild" (Parameter::Node) -> Node => Write,
    AdoptNode = 12 Element ["Document"] "adoptNode" (Parameter::Node) -> Node => Write,
    Remove = 21 Element ["Element"] "remove" () -> Void => Write,
    GetRootNode = 126 Element ["Node"] "getRootNode" (Parameter::BooleanDictionary("composed", false)) -> Node => Read,
    SubstringData = 138 Element ["CharacterData"] "substringData" (Parameter::UnsignedLong, Parameter::UnsignedLong) -> String => Read,
    CollectionItem = 143 Element ["NodeList","HTMLCollection"] "item" (Parameter::UnsignedLong) -> Node => Read,
    CommentConstructor = 168 Element [] "" (Parameter::OptionalString) -> Node => Read,
    CreateTextNode = 137 Element ["Document"] "createTextNode" (Parameter::String) -> Node => Read,
    CollectionNames = 167 Element [] "" () -> StringArray => Read,
    NamedItem = 144 Element ["HTMLCollection"] "namedItem" (Parameter::String) -> Node => Read,
} }

// Indexed exotic properties reuse ordinary operation IDs and result conversion.
type PropertyRoutes = (
    &'static str,
    BindingOp,
    BindingOp,
    Option<(BindingOp, BindingOp)>,
);
pub const INDEXED: &[PropertyRoutes] = {
    use BindingOp::*;
    &[
        ("DOMTokenList", TokenLength, TokenItem, None),
        ("NodeList", CollectionLength, CollectionItem, None),
        (
            "HTMLCollection",
            CollectionLength,
            CollectionItem,
            Some((NamedItem, CollectionNames)),
        ),
    ]
};

// Owners, name, getter, return type and optional setter with its input type.
pub type Property = (
    &'static [&'static str],
    &'static str,
    BindingOp,
    ResultKind,
    Option<(BindingOp, Signature)>,
);
pub fn properties() -> impl Iterator<Item = &'static Property> {
    DOMAIN_PROPERTIES.iter().chain(PROPERTIES)
}
const PROPERTIES: &[Property] = {
    use BindingOp::*;
    use ResultKind::*;
    const PARENTS: &[&str] = &["Document", "Element"];
    &[
        (
            &["Document"],
            "dir",
            DocumentDir,
            String,
            Some((SetDocumentDir, Signature(&[Parameter::String]))),
        ),
        (&["Node"], "childNodes", ChildNodes, Native, None),
        (
            &["Document"],
            "title",
            DocumentTitle,
            String,
            Some((SetDocumentTitle, Signature(&[Parameter::String]))),
        ),
        (
            &["Element"],
            "classList",
            ClassList,
            Native,
            Some((SetClassList, Signature(&[Parameter::String]))),
        ),
        (&["DOMTokenList"], "length", TokenLength, Integer, None),
        (
            &["DOMTokenList"],
            "value",
            TokenValue,
            String,
            Some((SetTokenValue, Signature(&[Parameter::String]))),
        ),
        (
            &["Document"],
            "implementation",
            Implementation,
            Native,
            None,
        ),
        (PARENTS, "children", Children, Native, None),
        (
            &["NodeList", "HTMLCollection"],
            "length",
            CollectionLength,
            Integer,
            None,
        ),
        (
            PARENTS,
            "childElementCount",
            ChildElementCount,
            Integer,
            None,
        ),
        (PARENTS, "firstElementChild", FirstElementChild, Node, None),
        (PARENTS, "lastElementChild", LastElementChild, Node, None),
        (
            &["Element"],
            "previousElementSibling",
            PreviousElementSibling,
            Node,
            None,
        ),
        (
            &["Element"],
            "nextElementSibling",
            NextElementSibling,
            Node,
            None,
        ),
        (
            &["HTMLIFrameElement"],
            "src",
            FrameSrc,
            String,
            Some((SetFrameSrc, Signature(&[Parameter::String]))),
        ),
        (
            &["HTMLIFrameElement"],
            "srcdoc",
            FrameSrcdoc,
            String,
            Some((SetFrameSrcdoc, Signature(&[Parameter::String]))),
        ),
        (
            &["HTMLScriptElement"],
            "src",
            ScriptSrc,
            String,
            Some((SetScriptSrc, Signature(&[Parameter::String]))),
        ),
        (
            &["HTMLScriptElement"],
            "async",
            ScriptAsync,
            Boolean,
            Some((SetScriptAsync, Signature(&[Parameter::Boolean]))),
        ),
        (
            &["HTMLScriptElement"],
            "type",
            ScriptType,
            String,
            Some((SetScriptType, Signature(&[Parameter::String]))),
        ),
        (
            &["HTMLScriptElement"],
            "noModule",
            ScriptNoModule,
            Boolean,
            Some((SetScriptNoModule, Signature(&[Parameter::Boolean]))),
        ),
        (
            &["HTMLElement"],
            "title",
            GetTitle,
            String,
            Some((SetTitle, Signature(&[Parameter::String]))),
        ),
        (
            &["HTMLElement"],
            "lang",
            GetLang,
            String,
            Some((SetLang, Signature(&[Parameter::String]))),
        ),
        (&["Document"], "body", Body, Node, None),
        (&["Document"], "URL", DocumentUrl, String, None),
        (&["Document"], "currentScript", CurrentScript, Node, None),
        (&["Document"], "documentURI", DocumentUri, String, None),
        (&["Document"], "readyState", ReadyState, String, None),
        (
            &["Document"],
            "documentElement",
            DocumentElement,
            Node,
            None,
        ),
        (&["Document"], "head", Head, Node, None),
        (
            &["HTMLScriptElement"],
            "text",
            ScriptText,
            String,
            Some((SetScriptText, Signature(&[Parameter::String]))),
        ),
        (
            &["HTMLScriptElement"],
            "textContent",
            ScriptTextContent,
            String,
            Some((SetScriptTextContent, Signature(&[Parameter::String]))),
        ),
        (
            &["HTMLScriptElement"],
            "innerText",
            ScriptInnerText,
            String,
            Some((SetScriptInnerText, Signature(&[Parameter::String]))),
        ),
    ]
};
