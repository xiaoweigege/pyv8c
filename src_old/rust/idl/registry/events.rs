use super::*;
pub(super) const EVENT_TARGET_PROTOTYPE: Group = (
    "EventTarget",
    Prototype,
    &[
        ("dispatchEvent", Operation(DispatchEvent, 1)),
        ("addEventListener", Operation(AddListener, 2)),
        ("removeEventListener", Operation(RemoveListener, 2)),
    ],
);
pub(super) const PROMISE_REJECTION_EVENT_PROTOTYPE: Group = (
    "PromiseRejectionEvent",
    Prototype,
    &[
        ("promise", Attribute(RejectionPromise, None)),
        ("reason", Attribute(RejectionReason, None)),
    ],
);
pub(super) const EVENT_PROTOTYPE: Group = (
    "Event",
    Prototype,
    &[
        ("type", Attribute(EventType, None)),
        ("target", Attribute(EventTargetValue, None)),
        ("currentTarget", Attribute(EventCurrent, None)),
        ("eventPhase", Attribute(EventPhase, None)),
        ("bubbles", Attribute(EventBubbles, None)),
        ("cancelable", Attribute(EventCancelable, None)),
        ("composed", Attribute(EventComposed, None)),
        ("defaultPrevented", Attribute(EventDefault, None)),
        ("preventDefault", Operation(PreventDefault, 0)),
    ],
);
pub(super) const EVENT_INSTANCE: Group = (
    "Event",
    Instance,
    &[("isTrusted", Attribute(EventTrusted, None))],
);
