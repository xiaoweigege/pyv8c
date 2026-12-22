//! Link callback shapes and ordered option fields once per IDL plan. JS
//! references remain with the engine; only the converted values cross back.
use super::{Action, Builder, Result, Slot};
use crate::data::Input::{self, *};

#[derive(Default, Clone, Copy)]
#[repr(u16)]
pub(crate) enum EffectInput {
    #[default]
    Empty,
    TextOptions,
    CallbackOptions,
    Wrapped,
    Function,
    Timer,
    TimerId,
    RealmFunction,
    NodeOptions,
    Flag,
    Handler,
    Value,
    NativeSequence,
    Scalar,
}

const FALSE: Input = Optional(&Boolean, Some("false"));
const OPTIONAL_FLAG: Input = Optional(&Boolean, None);
const EVENT: [(&str, Input); 3] = [
    ("bubbles", FALSE),
    ("cancelable", FALSE),
    ("composed", FALSE),
];

impl Builder<'_> {
    pub(super) fn effect_parameters(
        &mut self,
        slot: &mut Slot,
        owner: &str,
        key: &str,
        action: Action,
    ) -> Result<bool> {
        use Action::*;
        use EffectInput::*;
        let mut fields = Vec::new();
        let (input, required) = match (owner, key, action) {
            ("AbortController", "constructor", Construct)
            | ("AbortController" | "Request", "signal", Get)
            | ("AbortSignal", "reason" | "aborted", Get)
            | ("AbortSignal", "throwIfAborted", Method) => (Empty, 0),
            ("AbortController", "abort", Method) | ("AbortSignal", "abort", Static) => (Value, 0),
            ("AbortSignal", "any", Static) => {
                let mut field = super::Parameter::leaf(super::Conversion::Native);
                field.reserved_field = self.offset("AbortSignal")?;
                fields.push(field);
                (NativeSequence, 1)
            }
            ("AbortSignal", "timeout", Static) => (Scalar, 1),
            ("Window" | "HTMLElement" | "Document", "onload" | "onerror", Get | Set)
            | ("Document", "onreadystatechange", Get | Set)
            | ("AbortSignal", "onabort", Get | Set)
            | ("XMLHttpRequest", "onreadystatechange", Get | Set)
            | (
                "XMLHttpRequestEventTarget",
                "onabort" | "onerror" | "onload" | "onloadend" | "onloadstart" | "onprogress"
                | "ontimeout",
                Get | Set,
            ) => (if action == Set { Handler } else { Empty }, 0),
            ("ProgressEvent", "constructor", Construct) => {
                fields = self.fields(
                    "ProgressEventInit",
                    &[
                        EVENT[0],
                        EVENT[1],
                        EVENT[2],
                        ("lengthComputable", FALSE),
                        ("loaded", Optional(&Double, Some("0"))),
                        ("total", Optional(&Double, Some("0"))),
                    ],
                )?;
                (TextOptions, 1)
            }
            ("ProgressEvent", "lengthComputable" | "loaded" | "total" | "isTrusted", Get) => {
                (Empty, 0)
            }
            (
                "Worker"
                | "MessagePort"
                | "DedicatedWorkerGlobalScope"
                | "WorkerGlobalScope"
                | "Window",
                "onmessage" | "onmessageerror",
                Get | Set,
            )
            | ("Worker" | "WorkerGlobalScope", "onerror", Get | Set) => {
                (if action == Set { Handler } else { Empty }, 0)
            }
            (
                "MessageEvent",
                "data" | "ports" | "source" | "origin" | "lastEventId" | "isTrusted",
                Get,
            ) => (Empty, 0),
            ("EventTarget", "constructor", Construct) => (Empty, 0),
            ("EventTarget", "addEventListener", Method) => {
                fields = self.fields(
                    "AddEventListenerOptions",
                    &[
                        ("capture", FALSE),
                        ("once", FALSE),
                        ("passive", OPTIONAL_FLAG),
                        ("signal", Optional(&Native("AbortSignal"), None)),
                    ],
                )?;
                (CallbackOptions, 2)
            }
            ("EventTarget", "removeEventListener", Method) => {
                fields = self.fields("EventListenerOptions", &[("capture", FALSE)])?;
                (CallbackOptions, 2)
            }
            ("EventTarget", "dispatchEvent", Method) => (Wrapped, 1),
            ("Event", "constructor", Construct) => {
                fields = self.fields("EventInit", &EVENT)?;
                (TextOptions, 1)
            }
            ("CustomEvent", "constructor", Construct) => {
                fields = self.fields(
                    "CustomEventInit",
                    &[
                        EVENT[0],
                        EVENT[1],
                        EVENT[2],
                        ("detail", Optional(&AnyNull, Some("null"))),
                    ],
                )?;
                (TextOptions, 1)
            }
            ("Event", "cancelBubble" | "returnValue", Set) => (Flag, 0),
            (
                "Event",
                "type" | "bubbles" | "cancelable" | "composed" | "target" | "currentTarget"
                | "eventPhase" | "isTrusted" | "defaultPrevented" | "cancelBubble" | "returnValue"
                | "srcElement",
                Get,
            )
            | ("CustomEvent", "detail", Get)
            | (
                "Event",
                "preventDefault" | "stopPropagation" | "stopImmediatePropagation" | "composedPath",
                Method,
            )
            | ("MutationObserver", "disconnect" | "takeRecords", Method) => (Empty, 0),
            ("MutationObserver", "constructor", Construct) => (RealmFunction, 1),
            ("MutationObserver", "observe", Method) => {
                fields = self.fields(
                    "MutationObserverInit",
                    &[
                        ("attributeFilter", Optional(&Sequence(&Text), None)),
                        ("attributeOldValue", OPTIONAL_FLAG),
                        ("attributes", OPTIONAL_FLAG),
                        ("characterData", OPTIONAL_FLAG),
                        ("characterDataOldValue", OPTIONAL_FLAG),
                        ("childList", FALSE),
                        ("subtree", FALSE),
                    ],
                )?;
                (NodeOptions, 1)
            }
            ("Window" | "WorkerGlobalScope", "setTimeout" | "setInterval", Method) => (Timer, 1),
            ("Window" | "WorkerGlobalScope", "clearTimeout" | "clearInterval", Method) => {
                (TimerId, 0)
            }
            ("Window" | "WorkerGlobalScope", "queueMicrotask", Method) => (Function, 1),
            _ => return Ok(false),
        };
        slot.input = input;
        slot.required = required;
        slot.first = self.plan.parameters.len().try_into()?;
        slot.count = fields.len().try_into()?;
        self.plan.parameters.extend(fields);
        Ok(true)
    }
}
