macro_rules! operations {
    ($($name:ident $(= $id:literal)? $adapter:ident),* $(,)? ; $( $owner:literal $member:literal $key:literal $kind:ident $get:ident $(= $gid:literal)? $set:ident $(= $sid:literal)? ),* $(,)? ;
        $( $method:ident $(= $mid:literal)? $adapter_kind:ident [$($interface:literal),+] $key_name:literal ($($arg:expr),*) -> $result:ident => $access:ident ),* $(,)?
    ) => {
        #[repr(u16)]
        #[derive(Clone,Copy,Debug,PartialEq,Eq)]
        pub enum BindingOp { $($name $(= $id)?,)* $($get $(= $gid)?, $set $(= $sid)?,)* $($method $(= $mid)?,)* }
        #[derive(Clone,Copy,Debug,PartialEq,Eq)]
        pub enum OperationAdapter { Unused, Event, Timer, Performance, Document, Frame, Element, NodeProperty, Text, Observer, Resource }
        pub const OPS:&[(BindingOp,OperationAdapter)] = &[$((BindingOp::$name,OperationAdapter::$adapter),)* $((BindingOp::$get,OperationAdapter::Element),(BindingOp::$set,OperationAdapter::Element),)* $((BindingOp::$method,OperationAdapter::$adapter_kind),)*];
        pub const METHODS: &[Method] = &[$(Method {
            op:BindingOp::$method, owners:&[$($interface),+], name:$key_name,
            args:Signature(&[$($arg),*]), result:ResultKind::$result, access:Access::$access,
        }),*];
        pub const REFLECTIONS:&[Reflection] = &[$(Reflection {owner:$owner,member:$member,key:$key,kind:ReflectionKind::$kind,get:BindingOp::$get,set:BindingOp::$set}),*];
    };
}
use super::ResultKind;
#[derive(Debug)]
pub enum Parameter {
    UnsignedLong,
    String,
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
pub struct Reflection {
    pub owner: &'static str,
    pub member: &'static str,
    pub key: &'static str,
    pub kind: ReflectionKind,
    pub get: BindingOp,
    pub set: BindingOp,
}
pub enum ReflectionKind {
    String,
    Boolean,
}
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
operations! {
    IllegalConstructor = 0 Unused,
    Unsupported = 1 Unused,
    NodeType = 30 NodeProperty,
    OwnerDocument = 31 NodeProperty,
    Parent = 32 NodeProperty,
    FirstChild = 33 NodeProperty,
    LastChild = 34 NodeProperty,
    NextSibling = 35 NodeProperty,
    PreviousSibling = 36 NodeProperty,
    Realm = 37 Unused, // Reserved: no Window binding.
    IsConnected = 38 NodeProperty,
    DocumentElement = 39 NodeProperty,
    NodeName = 40 NodeProperty,
    LocalName = 41 NodeProperty,
    Body = 46 NodeProperty,
    Head = 47 NodeProperty,
    Implementation = 48 Element,
    ObserverConstructor = 50 Unused,
    Observe = 51 Observer,
    Disconnect = 52 Observer,
    TakeRecords = 53 Observer,
    DefaultView = 54 Document,
    ContentWindow = 55 Frame,
    ContentDocument = 56 Frame,
    DocumentUrl = 61 Document,
    ReadyState = 62 Document,
    TextContent = 63 Text,
    LoadHandler = 64 Event,
    SetLoadHandler = 65 Event,
    AddListener = 66 Event,
    RemoveListener = 67 Event,
    EventTrusted = 68 Event,
    StateHandler = 69 Event,
    SetStateHandler = 70 Event,
    ErrorHandler = 71 Event,
    SetErrorHandler = 72 Event,
    CurrentScript = 73 Document,
    ScriptSrc = 74 Element,
    SetScriptSrc = 75 Element,
    ScriptAsync = 76 Element,
    SetScriptAsync = 77 Element,
    SetScriptText = 78 Text,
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
    ResponseStatus = 108 Resource,
    ResponseUrl = 109 Resource,
    ResponseText = 110 Resource,
    ResponseJson = 159 Resource,
    ControllerConstructor = 111 Unused,
    ControllerSignal = 112 Resource,
    ControllerAbort = 113 Resource,
    SignalAborted = 114 Resource,
    SignalReason = 115 Resource,
    BodyUsed = 116 Resource,
    DocumentDir = 121 Element,
    SetDocumentDir = 122 Element,
    ParentElement = 127 Element,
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
    ;
    // Owner, IDL name, content attribute, conversion, getter and setter. Append only.
    "Element" "id" "id" String GetId = 42 SetId = 43,
    "Element" "className" "class" String GetClassName = 44 SetClassName = 45,
    "HTMLIFrameElement" "src" "src" String FrameSrc = 57 SetFrameSrc = 58,
    "HTMLIFrameElement" "srcdoc" "srcdoc" String FrameSrcdoc = 59 SetFrameSrcdoc = 60,
    "HTMLScriptElement" "type" "type" String ScriptType = 79 SetScriptType = 80,
    "HTMLScriptElement" "noModule" "nomodule" Boolean ScriptNoModule = 81 SetScriptNoModule = 82,
    "HTMLElement" "title" "title" String GetTitle = 117 SetTitle,
    "HTMLElement" "lang" "lang" String GetLang SetLang,
    ;
    CreateHTMLDocument = 49 Element ["DOMImplementation"] "createHTMLDocument" (Parameter::OptionalString) -> Node => Read,
    TokenItem = 150 Element ["DOMTokenList"] "item" (Parameter::UnsignedLong) -> NullableString => Read,
    TokenContains = 151 Element ["DOMTokenList"] "contains" (Parameter::String) -> Boolean => Read,
    TokenAdd = 152 Element ["DOMTokenList"] "add" (Parameter::VariadicStrings) -> Void => Write,
    TokenRemove = 153 Element ["DOMTokenList"] "remove" (Parameter::VariadicStrings) -> Void => Write,
    TokenToggle = 154 Element ["DOMTokenList"] "toggle" (Parameter::String, Parameter::OptionalBoolean) -> Boolean => Write,
    TokenReplace = 155 Element ["DOMTokenList"] "replace" (Parameter::String,Parameter::String) -> Boolean => Write,
    TokenString = 156 Element ["DOMTokenList"] "toString" () -> String => Read,
    CreateElement = 2 Element ["Document"] "createElement" (Parameter::String) -> Node => Read,
    GetAttribute = 7 Element ["Element"] "getAttribute" (Parameter::String) -> NullableString => Read,
    SetAttribute = 8 Element ["Element"] "setAttribute" (Parameter::String, Parameter::String) -> Void => Write,
    RemoveAttribute = 9 Element ["Element"] "removeAttribute" (Parameter::String) -> Void => Write,
    AppendChild = 10 Element ["Node"] "appendChild" (Parameter::Node) -> Node => Write,
    RemoveChild = 11 Element ["Node"] "removeChild" (Parameter::Node) -> Node => Write,
    AdoptNode = 12 Element ["Document"] "adoptNode" (Parameter::Node) -> Node => Write,
    QuerySelector = 13 Element ["Element", "Document"] "querySelector" (Parameter::String) -> Node => Read,
    Remove = 21 Element ["Element"] "remove" () -> Void => Write,
    HasAttribute = 22 Element ["Element"] "hasAttribute" (Parameter::String) -> Boolean => Read,
    GetElementById = 23 Element ["Document"] "getElementById" (Parameter::String) -> Node => Read,
    Contains = 123 Element ["Node"] "contains" (Parameter::NullableNode) -> Boolean => Read,
    HasChildNodes = 124 Element ["Node"] "hasChildNodes" () -> Boolean => Read,
    IsSameNode = 125 Element ["Node"] "isSameNode" (Parameter::NullableNode) -> Boolean => Read,
    GetRootNode = 126 Element ["Node"] "getRootNode" (Parameter::BooleanDictionary("composed", false)) -> Node => Read,
    CompareDocumentPosition = 133 Element ["Node"] "compareDocumentPosition" (Parameter::Node) -> Integer => Read,
    IsEqualNode = 134 Element ["Node"] "isEqualNode" (Parameter::NullableNode) -> Boolean => Read,
    HasAttributes = 135 Element ["Element"] "hasAttributes" () -> Boolean => Read,
    CreateTextNode = 137 Element ["Document"] "createTextNode" (Parameter::String) -> Node => Read,
    SubstringData = 138 Element ["CharacterData"] "substringData" (Parameter::UnsignedLong, Parameter::UnsignedLong) -> String => Read,
    GetAttributeNames = 139 Element ["Element"] "getAttributeNames" () -> StringArray => Read,
    CollectionItem = 143 Element ["NodeList","HTMLCollection"] "item" (Parameter::UnsignedLong) -> Node => Read,
    NamedItem = 144 Element ["HTMLCollection"] "namedItem" (Parameter::String) -> Node => Read,
    ToggleAttribute = 136 Element ["Element"] "toggleAttribute" (Parameter::String, Parameter::OptionalBoolean) -> Boolean => Write,
}

// Indexed exotic properties reuse ordinary operation IDs and result conversion.
pub const INDEXED: &[(&str, BindingOp, BindingOp, Option<BindingOp>)] = {
    use BindingOp::*;
    &[
        ("DOMTokenList", TokenLength, TokenItem, None),
        ("NodeList", CollectionLength, CollectionItem, None),
        (
            "HTMLCollection",
            CollectionLength,
            CollectionItem,
            Some(NamedItem),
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
pub const PROPERTIES: &[Property] = {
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
        (&["Node"], "parentElement", ParentElement, Node, None),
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
    ]
};
