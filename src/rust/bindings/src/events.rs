//! Effect adapters own no V8 values: callbacks and wrapper associations stay in V8.
mod signals;
use crate::diagnostics::{Reporter, runtime_log};
use pyv8c_web::{
    Action,
    events::{Dispatch, Source, Step},
};
pub(crate) use signals::{aborted, attach, deadline, retire, take_due};
use std::collections::HashMap;

#[derive(Default)]
pub(crate) struct Effects {
    next_callback: u64,
    signals: signals::Signals,
    dispatches: HashMap<u64, Dispatch>,
}

impl Effects {
    pub(crate) fn release(&mut self, id: u64) {
        self.dispatches.remove(&id);
        self.signals.release(id);
    }
}

use crate::{call::Session, reply};
use pyv8c_web::events::{self, Listener};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    slice,
};

#[repr(C)]
struct Args {
    receiver: u64,
    argument: u64,
    callback: u64,
    text: *const u16,
    length: usize,
    bits: u32,
    present: u32,
    values: *const u64,
    count: usize,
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
    DetailSlot,
    Observer,
    Watch,
    Disconnect,
    Take,
    Handler,
    SetHandler,
    Commands,
    ThrowValue,
    Number,
}
#[repr(C)]
#[derive(Default)]
pub(crate) struct Output {
    kind: Kind,
    release: bool,
    checkpoint: bool,
    handler: bool,
    refresh: bool,
    value: u64,
    data: *const std::ffi::c_void,
    length: usize,
    related: u64,
}
const _: () = assert!(size_of::<Args>() == 64 && size_of::<Output>() == 40);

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
    pub(crate) fn slice<T>(kind: Kind, values: &[T]) -> Self {
        Self {
            kind,
            data: values.as_ptr().cast(),
            length: values.len(),
            ..Default::default()
        }
    }
}

fn handler(s: &mut Session, receiver: u64, key: &str, action: Action, set: bool) -> Option<Output> {
    let target = s.objects.get_mut(&receiver)?;
    let kind = key.encode_utf16().collect::<Vec<_>>();
    let old = events::handler(target, &kind);
    if action == Action::Get {
        return Some(Output::new(Kind::Handler, old.unwrap_or_default()));
    }
    let id = match (old, set) {
        (None, false) => return Some(Output::default()),
        (Some(id), false) => {
            events::remove(target, &kind, id, false)?;
            id
        }
        (Some(id), true) => id,
        (None, true) => {
            s.effects.next_callback = s.effects.next_callback.checked_add(1)?;
            let callback = s.effects.next_callback;
            if !events::add(
                target,
                &kind,
                Listener {
                    callback,
                    capture: false,
                    once: false,
                    passive: false,
                    handler: true,
                    signal: 0,
                },
            ) {
                return None;
            }
            callback
        }
    };
    Some(Output {
        refresh: s.effects.signals.changed(target, receiver),
        ..Output::new(Kind::SetHandler, id)
    })
}

fn begin(
    session: &mut Session,
    slot: u32,
    args: &Args,
    text: &[u16],
    values: &[u64],
) -> Option<Output> {
    let reporter = Reporter::for_session(session);
    let plan = session.plan.clone();
    let index = plan.slots.get(slot as usize)?;
    if index.kind != crate::plan::CALLBACK {
        return None;
    }
    let owner = plan.name(plan.interfaces.get(index.owner as usize)?.name);
    let key = plan.name(index.member);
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
    if let Some(name) = key.strip_prefix("on") {
        let output = handler(
            session,
            receiver,
            name,
            plan.calls[slot as usize].action,
            args.present != 0,
        );
        if name == "message" && args.present != 0 {
            session.messages.start(receiver);
        }
        return output;
    }
    if matches!(owner, "AbortController" | "AbortSignal" | "Request") {
        return signals::operation(session, owner, key, args, values);
    }
    let flag = |bit: u32| args.bits & (1 << bit) != 0;
    if key == "constructor" {
        let mut object = if owner == "EventTarget" {
            events::target()
        } else {
            events::event(text, flag(0), flag(1), flag(2), owner == "CustomEvent")
        };
        if owner == "ProgressEvent" {
            let [loaded, total] = values else { return None };
            let loaded = f64::from_bits(*loaded);
            let total = f64::from_bits(*total);
            if !loaded.is_finite() || !total.is_finite() {
                return None;
            }
            object = events::progress(
                object,
                events::Progress {
                    computable: flag(3),
                    loaded,
                    total,
                },
            );
        }
        return Some(Output::new(Kind::Bind, session.insert(object)));
    }
    if matches!(owner, "Window" | "WorkerGlobalScope") {
        if key == "queueMicrotask" {
            runtime_log!(reporter, 0, "microtask.enqueued", {"realm":args.argument});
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
                runtime_log!(reporter, 0, "timer.scheduled", {"realm":args.argument,"timer":id,"delay_ms":args.bits as i32,"repeat":key == "setInterval"});
                Some(Output::new(Kind::Schedule, id.into()))
            }
            "clearTimeout" | "clearInterval" if timeline.timers.cancel(args.bits) => {
                runtime_log!(reporter, 0, "timer.cancelled", {"realm":args.argument,"timer":args.bits});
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
        if add && args.argument != 0 && aborted(session, args.argument) {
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
                signal: args.argument,
                handler: false,
            };
            if events::add(target, text, listener) {
                runtime_log!(reporter, 0, "event.listener.added", {"target":receiver,"event_type":String::from_utf16_lossy(text),"callback":callback,"capture":flag(0),"once":flag(1),"passive":flag(2)});
                let mut out = if args.callback == 0 {
                    Output::new(Kind::Retain, callback)
                } else {
                    Output::default()
                };
                out.refresh = session.effects.signals.changed(target, receiver);
                if args.argument != 0 {
                    session.effects.signals.watch(receiver, args.argument)?;
                    out.related = args.argument;
                }
                return Some(out);
            }
        } else if callback != 0
            && let Some(l) = events::remove(target, text, callback, flag(0))
        {
            runtime_log!(reporter, 0, "event.listener.removed", {"target":receiver,"event_type":String::from_utf16_lossy(text),"callback":callback});
            let mut out = if events::retained(target, callback) {
                Output::default()
            } else {
                Output::new(Kind::Release, callback)
            };
            out.refresh = session.effects.signals.changed(target, receiver);
            if l.signal != 0 && !events::observes(target, l.signal) {
                session.effects.signals.unwatch(receiver, l.signal);
                out.related = l.signal;
                out.release = true;
            }
            return Some(out);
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
        return dispatch(session, receiver, args.argument, Source::Script);
    }
    if owner == "MessageEvent"
        && plan.calls[slot as usize].action == Action::Get
        && key != "isTrusted"
        && let Some(meta) = session.messages.event_meta.get(&receiver)
    {
        return Some(match key {
            "data" => Output::new(Kind::DetailSlot, 0),
            "ports" => Output::new(Kind::DetailSlot, 1),
            "origin" => Output::slice(Kind::Text, &meta.origin),
            "source" => Output::new(Kind::Reference, meta.source),
            _ => return None,
        });
    }
    let event = session.objects.get_mut(&receiver)?;
    if plan.calls[slot as usize].action == Action::Set {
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
        "lengthComputable" => Output::boolean(state.progress.as_ref()?.computable),
        "loaded" => Output::new(Kind::Number, state.progress.as_ref()?.loaded.to_bits()),
        "total" => Output::new(Kind::Number, state.progress.as_ref()?.total.to_bits()),
        "type" => Output::slice(Kind::Text, &state.kind),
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

fn dispatch_log_level(kind: &[u16]) -> u8 {
    if [
        "progress",
        "mousemove",
        "pointermove",
        "touchmove",
        "wheel",
        "scroll",
    ]
    .iter()
    .any(|name| kind.iter().copied().eq(name.encode_utf16()))
    {
        0
    } else {
        1
    }
}

fn dispatch(session: &mut Session, receiver: u64, event: u64, source: Source) -> Option<Output> {
    let reporter = Reporter::for_session(session);
    let path = session.event_path(receiver)?;
    let window_document = session.window_document(*path.last()?);
    let is_node = session.is_node(receiver);
    let dispatch = Dispatch::begin(
        path,
        session.objects.get_mut(&event)?,
        is_node,
        source,
        window_document,
    )?;
    if let Some(state) = session.objects.get(&event).and_then(events::state) {
        runtime_log!(reporter, 0, "event.dispatch.started", {"event":event,"target":receiver,"event_type":String::from_utf16_lossy(&state.kind),"bubbles":state.bubbles,"cancelable":state.cancelable,"path_length":dispatch.path().len()});
    }
    session.effects.dispatches.insert(event, dispatch);
    Some(Output::new(Kind::Associate, event))
}

#[unsafe(no_mangle)]
extern "C" fn bindings_begin_external_event(
    session: &mut Session,
    target: u64,
    event: u64,
    out: *mut Output,
) -> bool {
    reply(out, || dispatch(session, target, event, Source::Host))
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

#[unsafe(no_mangle)]
extern "C" fn bindings_handler_result(session: &mut Session, event: u64, returned_false: bool) {
    if returned_false && let Some(event) = session.objects.get_mut(&event) {
        events::prevent_default(event);
    }
}

fn resume(session: &mut Session, receiver: u64, argument: u64, cancel: bool) -> Option<Output> {
    let reporter = Reporter::for_session(session);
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
            let target = target?;
            let event = event?;
            match dispatch.next(target, event)? {
                Step::Invoke {
                    callback,
                    release,
                    checkpoint,
                    handler,
                    detached,
                } => {
                    runtime_log!(reporter, 0, "event.listener.invoke", {"event":argument,"target":current,"callback":callback,"path_index":index,"phase":events::state(event).map(|e|e.phase),"once_released":release});
                    if detached != 0 {
                        session.effects.signals.unwatch(current, detached);
                    }
                    return Some(Output {
                        kind: Kind::Invoke,
                        refresh: session.effects.signals.changed(target, current),
                        handler,
                        related: detached,
                        value: callback,
                        release,
                        checkpoint,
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
    let result = calls.remove(&argument)?.finish(event);
    if let Some(state) = events::state(event) {
        let level = dispatch_log_level(&state.kind);
        runtime_log!(reporter, level, "event.dispatch.finished", {"event":argument,"target":receiver,"event_type":String::from_utf16_lossy(&state.kind),"interrupted":cancel,"default_prevented":state.default_prevented});
    }
    Some(Output::boolean(result))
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
        let mut event = events::event(
            &name.encode_utf16().collect::<Vec<_>>(),
            bubbles,
            false,
            false,
            false,
        );
        if name != "readystatechange"
            && let Some((loaded, total)) = crate::data::xhr::progress(session, target)
        {
            event = events::progress(
                event,
                events::Progress {
                    computable: total.is_some(),
                    loaded: loaded as f64,
                    total: total.unwrap_or_default() as f64,
                },
            );
        }
        let interface = *session.plan.classes.get(event.interface())?;
        let id = session.insert(event);
        let Some(mut result) = dispatch(session, target, id, Source::Host) else {
            session.objects.remove(&id);
            return None;
        };
        result.length = interface as usize;
        Some(result)
    })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_global(session: *mut Session, realm: u32) -> u64 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(session) = (unsafe { session.as_mut() }) else {
            return 0;
        };
        if !session.timelines.contains_key(&realm) {
            return 0;
        }
        let brand = if session.messages.worker().is_some() {
            "DedicatedWorkerGlobalScope"
        } else {
            "EventTarget"
        };
        let handle = session.insert(events::target_for(brand));
        session.messages.open(realm, handle);
        handle
    }))
    .unwrap_or(0)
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
        let values = if args.count == 0 {
            &[][..]
        } else if args.values.is_null() {
            return None;
        } else {
            unsafe { slice::from_raw_parts(args.values, args.count) }
        };
        begin(unsafe { session.as_mut() }?, slot, args, text, values)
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
