//! Dispatch for standalone EventTargets. JS callbacks run between steps,
//! while neither the target nor the event is borrowed by the dispatcher.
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
}

pub struct Event {
    pub kind: Vec<u16>,
    pub bubbles: bool,
    pub cancelable: bool,
    pub composed: bool,
    pub default_prevented: bool,
    pub trusted: bool,
    pub target: u64,
    pub current_target: u64,
    immediate: bool,
    pub stopped: bool,
    passive: bool,
}

pub fn target() -> Object {
    Object::new("EventTarget", None, Target::default())
}

pub fn target_for(interface: impl Into<std::borrow::Cow<'static, str>>) -> Object {
    Object::new(interface, Some("EventTarget"), Target::default())
}

pub fn event(kind: &[u16], bubbles: bool, cancelable: bool, composed: bool) -> Object {
    Object::new(
        "Event",
        None,
        Event {
            kind: kind.into(),
            bubbles,
            cancelable,
            composed,
            target: 0,
            current_target: 0,
            default_prevented: false,
            trusted: false,
            immediate: false,
            stopped: false,
            passive: false,
        },
    )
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

pub fn remove(target: &mut Object, kind: &[u16], callback: u64, capture: bool) -> bool {
    let Some(data) = target.borrow::<Target>("EventTarget") else {
        return false;
    };
    let id = data.listeners.iter().find_map(|(&id, (key, current))| {
        (key == kind && current.callback == callback && current.capture == capture).then_some(id)
    });
    id.is_some_and(|id| data.listeners.remove(&id).is_some())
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

pub struct Dispatch {
    after: u64,
    limit: u64,
}

impl Dispatch {
    pub fn begin(target_id: u64, target: &Object, event: &mut Object) -> Option<Self> {
        let target = target.data.downcast_ref::<Target>()?;
        let event = event.borrow::<Event>("Event")?;
        if target_id == 0 || event.current_target != 0 {
            return None;
        }
        event.target = target_id;
        event.current_target = target_id;
        event.trusted = false;
        Some(Self {
            after: 0,
            limit: target.last,
        })
    }

    pub fn lifecycle(target_id: u64, target: &Object, event: &mut Object) -> Option<Self> {
        let dispatch = Self::begin(target_id, target, event)?;
        event.borrow::<Event>("Event")?.trusted = true;
        Some(dispatch)
    }

    pub fn next(&mut self, target: &mut Object, event: &mut Object) -> Option<Listener> {
        let event = event.borrow::<Event>("Event")?;
        let target = target.borrow::<Target>("EventTarget")?;
        if event.immediate || self.after == self.limit {
            return None;
        }
        // A target-only dispatch uses registration order. The high water mark
        // excludes new registrations, even after removing and re-adding one.
        let (&id, (_, entry)) = target
            .listeners
            .range(self.after + 1..=self.limit)
            .find(|(_, (kind, _))| kind == &event.kind)?;
        self.after = id;
        let entry = *entry;
        if entry.once {
            target.listeners.remove(&id);
        }
        event.passive = entry.passive;
        Some(entry)
    }

    pub fn finish(self, event: &mut Object) -> bool {
        let Some(event) = event.borrow::<Event>("Event") else {
            return false;
        };
        event.current_target = 0;
        event.immediate = false;
        event.stopped = false;
        event.passive = false;
        !event.default_prevented
    }
}
