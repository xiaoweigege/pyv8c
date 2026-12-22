//! Freeze the event path once, then sample listeners per target and phase.
//! JS runs between steps with no borrow of the dispatch, event or tree.
use crate::Object;
use std::collections::BTreeMap;

#[derive(Default)]
struct Target {
    last: u64,
    listeners: BTreeMap<u64, (Vec<u16>, Listener)>,
}

#[derive(Clone, Copy)]
pub struct Listener {
    pub callback: u64,
    pub capture: bool,
    pub once: bool,
    pub passive: bool,
    pub handler: bool,
    pub signal: u64,
}

pub struct Progress {
    pub computable: bool,
    pub loaded: f64,
    pub total: f64,
}

pub struct Event {
    pub progress: Option<Progress>,
    pub kind: Vec<u16>,
    pub bubbles: bool,
    pub cancelable: bool,
    pub composed: bool,
    pub default_prevented: bool,
    pub trusted: bool,
    pub target: u64,
    pub current_target: u64,
    pub phase: u8,
    immediate: bool,
    pub stopped: bool,
    passive: bool,
}

/// The controller owns no V8 values. Its signal identity is session-scoped.
pub fn controller() -> Object {
    Object::new("AbortController", None, ())
}

pub fn target() -> Object {
    Object::new("EventTarget", None, Target::default())
}

pub fn target_for(interface: impl Into<std::borrow::Cow<'static, str>>) -> Object {
    Object::new(interface, Some("EventTarget"), Target::default())
}

pub fn event(
    kind: &[u16],
    bubbles: bool,
    cancelable: bool,
    composed: bool,
    custom: bool,
) -> Object {
    event_type(
        if custom { "CustomEvent" } else { "Event" },
        custom.then_some("Event"),
        kind,
        bubbles,
        cancelable,
        composed,
    )
}

pub fn message_event(kind: &[u16]) -> Object {
    event_type("MessageEvent", Some("Event"), kind, false, false, false)
}

fn event_type(
    interface: &'static str,
    base: Option<&'static str>,
    kind: &[u16],
    bubbles: bool,
    cancelable: bool,
    composed: bool,
) -> Object {
    Object::new(
        interface,
        base,
        Event {
            progress: None,
            kind: kind.into(),
            bubbles,
            cancelable,
            composed,
            target: 0,
            current_target: 0,
            phase: 0,
            default_prevented: false,
            trusted: false,
            immediate: false,
            stopped: false,
            passive: false,
        },
    )
}

pub fn progress(mut event: Object, values: Progress) -> Object {
    if let Some(state) = event.borrow::<Event>("Event") {
        state.progress = Some(values);
        event.interface = "ProgressEvent".into();
        event.base = Some("Event");
    }
    event
}

pub fn state(event: &Object) -> Option<&Event> {
    event.data.downcast_ref()
}

pub fn add(target: &mut Object, kind: &[u16], listener: Listener) -> bool {
    let Some(data) = target.borrow::<Target>("EventTarget") else {
        return false;
    };
    if data.listeners.values().any(|(key, current)| {
        key == kind && current.callback == listener.callback && current.capture == listener.capture
    }) {
        return false;
    }
    let Some(id) = data.last.checked_add(1) else {
        return false;
    };
    data.last = id;
    data.listeners.insert(id, (kind.into(), listener));
    true
}

/// Handler attributes occupy one distinct listener position, independent of
/// addEventListener even when the same JavaScript function is used for both.
pub fn handler(target: &Object, kind: &[u16]) -> Option<u64> {
    target
        .data
        .downcast_ref::<Target>()?
        .listeners
        .values()
        .find_map(|(name, l)| (name == kind && l.handler).then_some(l.callback))
}

pub fn remove(target: &mut Object, kind: &[u16], callback: u64, capture: bool) -> Option<Listener> {
    let data = target.borrow::<Target>("EventTarget")?;
    let id = data.listeners.iter().find_map(|(&id, (key, current))| {
        (key == kind && current.callback == callback && current.capture == capture).then_some(id)
    });
    data.listeners.remove(&id?).map(|(_, entry)| entry)
}

pub fn has_abort_listener(target: &Object) -> bool {
    target.data.downcast_ref::<Target>().is_some_and(|data| {
        data.listeners
            .values()
            .any(|(name, _)| name.iter().copied().eq("abort".encode_utf16()))
    })
}

pub fn observes(target: &Object, signal: u64) -> bool {
    target.data.downcast_ref::<Target>().is_some_and(|data| {
        data.listeners
            .values()
            .any(|(_, entry)| entry.signal == signal)
    })
}

/// Removing one registration need not release a callback used by another.
pub fn detach(target: &mut Object, signal: u64) -> Vec<u64> {
    let Some(data) = target.borrow::<Target>("EventTarget") else {
        return vec![];
    };
    let mut ids = std::collections::BTreeSet::new();
    data.listeners.retain(|_, (_, entry)| {
        if entry.signal != signal {
            return true;
        }
        ids.insert(entry.callback);
        false
    });
    for (_, entry) in data.listeners.values() {
        ids.remove(&entry.callback);
    }
    ids.into_iter().collect()
}

pub fn retained(target: &Object, callback: u64) -> bool {
    target.data.downcast_ref::<Target>().is_some_and(|data| {
        data.listeners
            .values()
            .any(|(_, entry)| entry.callback == callback)
    })
}

pub fn prevent_default(event: &mut Object) {
    if let Some(event) = event.borrow::<Event>("Event") {
        event.default_prevented |= event.cancelable && !event.passive;
    }
}

pub fn stop(event: &mut Object, immediate: bool) {
    if let Some(event) = event.borrow::<Event>("Event") {
        event.stopped = true;
        event.immediate |= immediate;
    }
}

enum Pass {
    // Blink's EventTarget::DispatchEventInternal invokes the target's listeners
    // in registration order. A Node takes two passes even when disconnected.
    Standalone,
    Capture,
    Bubble,
}

pub struct Dispatch {
    path: Vec<u64>,
    source: Source,
    index: usize,
    pass: Pass,
    after: u64,
    limit: Option<u64>,
}

#[derive(Clone, Copy)]
pub enum Source {
    Script,
    Host,
}

pub enum Step {
    Invoke {
        callback: u64,
        release: bool,
        checkpoint: bool,
        handler: bool,
        detached: u64,
    },
    Advance,
    Done,
}

impl Dispatch {
    /// The path runs from the receiver to its root. When the root is a
    /// browsing Window, window_document identifies the associated document.
    pub fn begin(
        mut path: Vec<u64>,
        event: &mut Object,
        node: bool,
        source: Source,
        window_document: Option<u64>,
    ) -> Option<Self> {
        let target = *path.first()?;
        let event = event.borrow::<Event>("Event")?;
        if event.current_target != 0 {
            return None;
        }
        let load = event.kind.iter().copied().eq("load".encode_utf16());
        // Node load events stop at their Document. The Window's own native
        // load uses the legacy target override but is dispatched on Window.
        if node && load && window_document.is_some() {
            path.pop();
        }
        let trusted = matches!(source, Source::Host);
        event.target = if trusted && !node && load {
            window_document.unwrap_or(target)
        } else {
            target
        };
        event.current_target = target;
        event.trusted = trusted;
        Some(Self {
            source,
            index: path.len() - 1,
            path,
            pass: if node {
                Pass::Capture
            } else {
                Pass::Standalone
            },
            after: 0,
            limit: None,
        })
    }

    pub fn path(&self) -> &[u64] {
        &self.path
    }

    pub fn index(&self) -> usize {
        self.index
    }

    pub fn next(&mut self, target: &mut Object, event: &mut Object) -> Option<Step> {
        let event = event.borrow::<Event>("Event")?;
        let target = target.borrow::<Target>("EventTarget")?;
        if event.immediate || (self.limit.is_none() && event.stopped) {
            return Some(Step::Done);
        }

        // Removals take effect immediately. New registrations wait until a
        // later pass, including a target's second pass during this dispatch.
        let limit = *self.limit.get_or_insert(target.last);
        if self.after < limit
            && let Some((&id, (_, entry))) =
                target
                    .listeners
                    .range(self.after + 1..=limit)
                    .find(|(_, (kind, listener))| {
                        kind == &event.kind
                            && match self.pass {
                                Pass::Standalone => true,
                                Pass::Capture => listener.capture,
                                Pass::Bubble => !listener.capture,
                            }
                    })
        {
            let entry = *entry;
            self.after = id;
            event.current_target = self.path[self.index];
            event.phase = if self.index == 0 {
                2
            } else if matches!(self.pass, Pass::Capture) {
                1
            } else {
                3
            };
            event.passive = entry.passive;
            if entry.once {
                target.listeners.remove(&id);
            }
            return Some(Step::Invoke {
                callback: entry.callback,
                handler: entry.handler,
                detached: if entry.once
                    && entry.signal != 0
                    && !target
                        .listeners
                        .values()
                        .any(|(_, l)| l.signal == entry.signal)
                {
                    entry.signal
                } else {
                    0
                },
                // Script dispatchEvent retains its caller's JS stack. Only
                // a host invocation can return to an empty stack here.
                checkpoint: matches!(self.source, Source::Host),
                release: entry.once
                    && !target
                        .listeners
                        .values()
                        .any(|(_, l)| l.callback == entry.callback),
            });
        }

        if event.stopped {
            return Some(Step::Done);
        }
        match self.pass {
            Pass::Capture if self.index > 0 => self.index -= 1,
            Pass::Capture => self.pass = Pass::Bubble,
            Pass::Bubble if event.bubbles && self.index + 1 < self.path.len() => self.index += 1,
            _ => return Some(Step::Done),
        }
        self.limit = None;
        self.after = 0;
        Some(Step::Advance)
    }

    pub fn finish(self, event: &mut Object) -> bool {
        let Some(event) = event.borrow::<Event>("Event") else {
            return false;
        };
        event.current_target = 0;
        event.phase = 0;
        event.immediate = false;
        event.stopped = false;
        event.passive = false;
        !event.default_prevented
    }
}
