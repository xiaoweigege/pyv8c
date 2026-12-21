//! Effect adapters own no V8 values: callbacks and wrapper associations stay in V8.
use pyv8c_web::{
    Action,
    events::{Dispatch, Step},
};
use std::collections::HashMap;

#[derive(Default)]
pub(crate) struct Effects {
    next_callback: u64,
    dispatches: HashMap<u64, Dispatch>,
}

impl Effects {
    pub(crate) fn release(&mut self, id: u64) {
        self.dispatches.remove(&id);
    }
}

pub(crate) fn supports(interface: &str, key: &str) -> bool {
    matches!(
        (interface, key),
        (
            "EventTarget",
            "constructor" | "addEventListener" | "removeEventListener" | "dispatchEvent"
        ) | (
            "Event",
            "constructor"
                | "type"
                | "bubbles"
                | "cancelable"
                | "composed"
                | "target"
                | "currentTarget"
                | "eventPhase"
                | "isTrusted"
                | "defaultPrevented"
                | "cancelBubble"
                | "preventDefault"
                | "stopPropagation"
                | "stopImmediatePropagation"
                | "returnValue"
                | "srcElement"
                | "composedPath"
        ) | ("CustomEvent", "constructor" | "detail")
            | (
                "MutationObserver",
                "constructor" | "observe" | "disconnect" | "takeRecords"
            )
            | (
                "Window",
                "queueMicrotask" | "setTimeout" | "setInterval" | "clearTimeout" | "clearInterval"
            )
    )
}

use crate::{call::Session, reply};
use pyv8c_web::events::{self, Listener};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    slice,
};

#[repr(u32)]
#[derive(Clone, Copy)]
enum Input {
    Empty = 1,
    TextOptions,
    CallbackOptions,
    Wrapped,
    Function,
    Timer,
    TimerId,
    CustomOptions,
    Observer,
    Watch,
    Boolean,
}

#[repr(C)]
struct Spec {
    input: Input,
    required: u32,
    options: *const u8,
}
#[repr(C)]
struct Args {
    receiver: u64,
    argument: u64,
    callback: u64,
    text: *const u16,
    length: usize,
    bits: u32,
    present: u32,
}
#[repr(u32)]
#[derive(Default)]
pub(crate) enum Kind {
    #[default]
    Undefined,
    Boolean,
    Integer,
    Text,
    Bind,
    Retain,
    Release,
    Associate,
    Invoke,
    Reference,
    Sequence,
    Throw,
    Enqueue,
    Schedule,
    Cancel,
    Detail,
    Observer,
    Watch,
    Disconnect,
    Take,
}
#[repr(C)]
#[derive(Default)]
pub(crate) struct Output {
    kind: Kind,
    release: u32,
    value: u64,
    text: *const u16,
    length: usize,
}
const _: () =
    assert!(size_of::<Spec>() == 16 && size_of::<Args>() == 48 && size_of::<Output>() == 32);

impl Output {
    pub(crate) fn new(kind: Kind, value: u64) -> Self {
        Self {
            kind,
            value,
            ..Default::default()
        }
    }
    fn boolean(value: bool) -> Self {
        Self::new(Kind::Boolean, value.into())
    }
}

fn operation(session: &Session, slot: u32) -> Option<(&str, &str)> {
    let slot = session.plan.slots.get(slot as usize)?;
    let owner = session.plan.interfaces.get(slot.owner as usize)?;
    let interface = session.name(owner.name);
    let key = session.name(slot.member);
    supports(interface, key).then_some((interface, key))
}

fn spec(session: &Session, slot: u32, id: u64, global: bool) -> Option<Spec> {
    use Input::*;
    let (owner, key) = operation(session, slot)?;
    if key != "constructor"
        && !(global && owner == "Window")
        && !session
            .objects
            .get(&id)
            .is_some_and(|obj| obj.supports(owner))
    {
        return None;
    }
    let (input, required, options) = match (owner, key) {
        ("Event", "constructor") => (TextOptions, 1, &b"bubbles\0cancelable\0composed\0\0"[..]),
        ("CustomEvent", "constructor") => {
            (CustomOptions, 1, &b"bubbles\0cancelable\0composed\0\0"[..])
        }
        ("MutationObserver", "constructor") => (Observer, 1, &b"\0"[..]),
        ("MutationObserver", "observe") => (Watch, 1, &b"attributeFilter\0attributeOldValue\0attributes\0characterData\0characterDataOldValue\0childList\0subtree\0\0"[..]),
        ("Event", "cancelBubble" | "returnValue")
            if session.plan.actions[slot as usize] == Action::Set =>
        {
            (Boolean, 0, &b"\0"[..])
        }
        (_, "addEventListener") => (CallbackOptions, 2, &b"capture\0once\0passive\0\0"[..]),
        (_, "removeEventListener") => (CallbackOptions, 2, &b"capture\0\0"[..]),
        (_, "dispatchEvent") => (Wrapped, 1, &b"\0"[..]),
        ("Window", "setTimeout" | "setInterval") => (Timer, 1, &b"\0"[..]),
        ("Window", "clearTimeout" | "clearInterval") => (TimerId, 0, &b"\0"[..]),
        (_, "queueMicrotask") => (Function, 1, &b"\0"[..]),
        _ => (Empty, 0, &b"\0"[..]),
    };
    Some(Spec {
        input,
        required,
        options: options.as_ptr(),
    })
}

fn begin(session: &mut Session, slot: u32, args: &Args, text: &[u16]) -> Option<Output> {
    let plan = session.plan.clone();
    let index = plan.slots.get(slot as usize)?;
    let owner = std::ffi::CStr::from_bytes_until_nul(
        &plan.strings[plan.interfaces.get(index.owner as usize)?.name as usize..],
    )
    .ok()?
    .to_str()
    .ok()?;
    let key = std::ffi::CStr::from_bytes_until_nul(&plan.strings[index.member as usize..])
        .ok()?
        .to_str()
        .ok()?;
    if !supports(owner, key) {
        return None;
    }
    if owner == "MutationObserver" {
        return super::service::observer::operation(
            session,
            key,
            args.receiver,
            args.argument,
            args.bits,
            args.present,
            text,
        );
    }
    let receiver = args.receiver;
    let flag = |bit: u32| args.bits & (1 << bit) != 0;
    if key == "constructor" {
        let object = if owner == "EventTarget" {
            events::target()
        } else {
            events::event(text, flag(0), flag(1), flag(2), owner == "CustomEvent")
        };
        return Some(Output::new(Kind::Bind, session.insert(object)));
    }
    if owner == "Window" {
        if key == "queueMicrotask" {
            return Some(Output::new(Kind::Enqueue, 0));
        }
        let timeline = session
            .timelines
            .get_mut(&u32::try_from(args.argument).ok()?)?;
        return match key {
            "setTimeout" | "setInterval" => {
                if args.present == 0 {
                    return Some(Output::new(Kind::Integer, 0));
                }
                let id = timeline.timers.schedule(
                    args.bits as i32,
                    key == "setInterval",
                    std::time::Instant::now(),
                )?;
                Some(Output::new(Kind::Schedule, id.into()))
            }
            "clearTimeout" | "clearInterval" if timeline.timers.cancel(args.bits) => {
                Some(Output::new(Kind::Cancel, args.bits.into()))
            }
            "clearTimeout" | "clearInterval" => Some(Output::default()),
            _ => None,
        };
    }
    let add = key == "addEventListener";
    if add || key == "removeEventListener" {
        if args.present == 0 {
            return Some(Output::default());
        }
        let target = session.objects.get_mut(&receiver)?;
        let callback = args.callback;
        if add {
            let callback = if callback == 0 {
                session.effects.next_callback = session.effects.next_callback.checked_add(1)?;
                session.effects.next_callback
            } else {
                callback
            };
            let listener = Listener {
                callback,
                capture: flag(0),
                once: flag(1),
                passive: flag(2),
            };
            if events::add(target, text, listener) && args.callback == 0 {
                return Some(Output::new(Kind::Retain, callback));
            }
        } else if callback != 0
            && events::remove(target, text, callback, flag(0))
            && !events::retained(target, callback)
        {
            return Some(Output::new(Kind::Release, callback));
        }
        return Some(Output::default());
    }
    if key == "dispatchEvent" {
        if receiver == args.argument {
            return None;
        }
        let event = events::state(session.objects.get(&args.argument)?)?;
        if event.current_target != 0 {
            let error = pyv8c_web::exception::DomException::new(
                "Failed to execute 'dispatchEvent' on 'EventTarget': The event is already being dispatched.".into(),
                "InvalidStateError".into(),
            );
            return Some(Output {
                kind: Kind::Throw,
                length: *plan.classes.get("DOMException")? as usize,
                value: session.insert(error.into_object()),
                ..Default::default()
            });
        };
        return dispatch(session, receiver, args.argument, false);
    }
    let event = session.objects.get_mut(&receiver)?;
    if plan.actions[slot as usize] == Action::Set {
        match key {
            "cancelBubble" if flag(0) => events::stop(event, false),
            "returnValue" if !flag(0) => events::prevent_default(event),
            "cancelBubble" | "returnValue" => {}
            _ => return None,
        }
        return Some(Output::default());
    }
    let state = events::state(event)?;
    Some(match key {
        "detail" => Output::new(Kind::Detail, 0),
        "type" => Output {
            kind: Kind::Text,
            text: state.kind.as_ptr(),
            length: state.kind.len(),
            ..Default::default()
        },
        "target" | "srcElement" => Output::new(Kind::Reference, state.target),
        "currentTarget" => Output::new(Kind::Reference, state.current_target),
        "composedPath" => Output::new(Kind::Sequence, receiver),
        "eventPhase" => Output::new(Kind::Integer, state.phase.into()),
        "bubbles" => Output::boolean(state.bubbles),
        "cancelable" => Output::boolean(state.cancelable),
        "composed" => Output::boolean(state.composed),
        "isTrusted" => Output::boolean(state.trusted),
        "defaultPrevented" => Output::boolean(state.default_prevented),
        "returnValue" => Output::boolean(!state.default_prevented),
        "cancelBubble" => Output::boolean(state.stopped),
        "preventDefault" => {
            events::prevent_default(event);
            Output::default()
        }
        "stopPropagation" | "stopImmediatePropagation" => {
            events::stop(event, key == "stopImmediatePropagation");
            Output::default()
        }
        _ => return None,
    })
}

fn dispatch(session: &mut Session, receiver: u64, event: u64, trusted: bool) -> Option<Output> {
    let path = session.event_path(receiver)?;
    let window_document = session.window_document(*path.last()?);
    let is_node = session.is_node(receiver);
    let dispatch = Dispatch::begin(
        path,
        session.objects.get_mut(&event)?,
        is_node,
        trusted,
        window_document,
    )?;
    session.effects.dispatches.insert(event, dispatch);
    Some(Output::new(Kind::Associate, event))
}

// The path slice belongs to the active dispatch and remains stable through
// listener reentry. Links are only requested before the first V8 callback.
#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_event_path(
    session: &Session,
    event: u64,
    handles: &mut *const u64,
    count: &mut usize,
    links: *mut crate::service::Output,
) -> bool {
    let Some(dispatch) = session.effects.dispatches.get(&event) else {
        *handles = std::ptr::null();
        *count = 0;
        return links.is_null();
    };
    *handles = dispatch.path().as_ptr();
    *count = dispatch.path().len();
    if let Some(out) = unsafe { links.as_mut() } {
        session.export_links(out);
    }
    true
}

fn resume(session: &mut Session, receiver: u64, argument: u64, cancel: bool) -> Option<Output> {
    let calls = &mut session.effects.dispatches;
    let dispatch = calls.get_mut(&argument)?;
    if dispatch.path()[0] != receiver {
        return None;
    }
    if !cancel {
        loop {
            let index = dispatch.index();
            let current = dispatch.path()[index];
            let [target, event] = session.objects.get_disjoint_mut([&current, &argument]);
            match dispatch.next(target?, event?)? {
                Step::Invoke { callback, release } => {
                    return Some(Output {
                        kind: Kind::Invoke,
                        value: callback,
                        release: release.into(),
                        length: index,
                        ..Default::default()
                    });
                }
                Step::Advance => continue,
                Step::Done => break,
            }
        }
    }
    let event = session.objects.get_mut(&argument)?;
    Some(Output::boolean(calls.remove(&argument)?.finish(event)))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_lifecycle(
    session: *mut Session,
    target: u64,
    name: *const std::ffi::c_char,
    bubbles: bool,
    out: *mut Output,
) -> bool {
    reply(out, || {
        let session = unsafe { session.as_mut() }?;
        if name.is_null() {
            return None;
        }
        let name = unsafe { std::ffi::CStr::from_ptr(name) }.to_str().ok()?;
        let interface = *session.plan.classes.get("Event")?;
        let event = events::event(
            &name.encode_utf16().collect::<Vec<_>>(),
            bubbles,
            false,
            false,
            false,
        );
        let id = session.insert(event);
        let Some(mut result) = dispatch(session, target, id, true) else {
            session.objects.remove(&id);
            return None;
        };
        result.length = interface as usize;
        Some(result)
    })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_global(session: *mut Session) -> u64 {
    catch_unwind(AssertUnwindSafe(|| {
        unsafe { session.as_mut() }.map_or(0, |session| session.insert(events::target()))
    }))
    .unwrap_or(0)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_effect_spec(
    session: *const Session,
    slot: u32,
    receiver: u64,
    global: bool,
    out: *mut Spec,
) -> bool {
    reply(out, || {
        spec(unsafe { session.as_ref() }?, slot, receiver, global)
    })
}
#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_effect(
    session: *mut Session,
    slot: u32,
    args: *const Args,
    out: *mut Output,
) -> bool {
    reply(out, || {
        let args = unsafe { args.as_ref() }?;
        let text = if args.length == 0 {
            &[]
        } else if args.text.is_null() || args.length > i32::MAX as usize {
            return None;
        } else {
            unsafe { slice::from_raw_parts(args.text, args.length) }
        };
        begin(unsafe { session.as_mut() }?, slot, args, text)
    })
}
#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_resume(
    session: *mut Session,
    receiver: u64,
    argument: u64,
    cancel: bool,
    out: *mut Output,
) -> bool {
    reply(out, || {
        resume(unsafe { session.as_mut() }?, receiver, argument, cancel)
    })
}
