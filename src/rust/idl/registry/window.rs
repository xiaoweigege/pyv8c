use super::*;
pub(super) const PERFORMANCE_PROTOTYPE: Group = (
    "Performance",
    Prototype,
    &[
        ("now", Operation(ClockNow, 0)),
        ("timeOrigin", Attribute(TimeOrigin, None)),
    ],
);
pub(super) const WINDOW_INSTANCE: Group = (
    "Window",
    Instance,
    &[
        ("onload", Attribute(LoadHandler, Some(SetLoadHandler))),
        ("onerror", Attribute(ErrorHandler, Some(SetErrorHandler))),
        (
            "onunhandledrejection",
            Attribute(UnhandledHandler, Some(SetUnhandledHandler)),
        ),
        (
            "onrejectionhandled",
            Attribute(HandledHandler, Some(SetHandledHandler)),
        ),
        ("setTimeout", Operation(SetTimeout, 1)),
        ("setInterval", Operation(SetInterval, 1)),
        ("clearTimeout", Operation(ClearTimer, 0)),
        ("clearInterval", Operation(ClearTimer, 0)),
        ("performance", Reference("Performance", Replaceable)),
        ("queueMicrotask", Operation(QueueMicrotask, 1)),
        ("fetch", Operation(Fetch, 1)),
        ("navigator", Reference("Navigator", Ordinary)),
        ("clientInformation", Reference("Navigator", Replaceable)),
        ("screen", Reference("Screen", Replaceable)),
        ("history", Reference("History", Ordinary)),
        ("location", Reference("Location", Ordinary)),
    ],
);
pub(super) const NAVIGATOR_PROTOTYPE: Group = (
    "Navigator",
    Prototype,
    &[
        ("clipboard", Reference("Clipboard", Ordinary)),
        ("permissions", Reference("Permissions", Ordinary)),
    ],
);
pub(super) const SCREEN_PROTOTYPE: Group = (
    "Screen",
    Prototype,
    &[("orientation", Reference("ScreenOrientation", Ordinary))],
);
pub(super) const RESPONSE_PROTOTYPE: Group = (
    "Response",
    Prototype,
    &[
        ("status", Attribute(ResponseStatus, None)),
        ("url", Attribute(ResponseUrl, None)),
        ("text", Operation(ResponseText, 0)),
        ("json", Operation(ResponseJson, 0)),
        ("bodyUsed", Attribute(BodyUsed, None)),
    ],
);
pub(super) const CONTROLLER: Group = (
    "AbortController",
    Prototype,
    &[
        ("signal", Attribute(ControllerSignal, None)),
        ("abort", Operation(ControllerAbort, 0)),
    ],
);
pub(super) const SIGNAL: Group = (
    "AbortSignal",
    Prototype,
    &[
        ("aborted", Attribute(SignalAborted, None)),
        ("reason", Attribute(SignalReason, None)),
    ],
);
