//! Listener identity and dispatch are independent of V8. CallbackId identifies
//! one registration; removing then re-adding a function always gets a new id.
mod dispatch;
mod instance;
pub(crate) use instance::EventState;
pub(crate) mod rejection;
use crate::error::ErrorCode;
pub(crate) use dispatch::{DispatchMode, Invocation};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Target {
    Window(u64),
    Node(u64),
    Object(u64),
}
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Kind {
    Load,
    Error,
    Ready,
    Parsed,
    Custom(std::sync::Arc<str>),
}
impl Kind {
    pub fn parse(name: &str) -> Result<Self, ErrorCode> {
        match name {
            "load" => Ok(Self::Load),
            "error" => Ok(Self::Error),
            "readystatechange" => Ok(Self::Ready),
            "DOMContentLoaded" => Ok(Self::Parsed),
            _ => Ok(Self::Custom(name.into())),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Ord, PartialOrd)]
pub(crate) struct CallbackId(pub u64);
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Key {
    Handler,
    Function { identity: u64, capture: bool },
}
impl Key {
    fn capture(self) -> bool {
        matches!(self, Self::Function { capture: true, .. })
    }
}
struct Listener {
    key: Key,
    once: bool,
}
#[derive(Default)]
pub(crate) struct Events {
    next: u64,
    lists: HashMap<(Target, Kind), BTreeMap<CallbackId, Listener>>,
    objects: HashMap<u64, u64>,
    pub retired: Vec<CallbackId>,
}
impl Events {
    fn allocate(&mut self) -> Result<u64, ErrorCode> {
        self.next = self.next.checked_add(1).ok_or(ErrorCode::Overflow)?;
        Ok(self.next)
    }
    pub fn object(&mut self, realm: u64) -> Result<u64, ErrorCode> {
        let id = self.allocate()?;
        self.objects.insert(id, realm);
        Ok(id)
    }
    pub fn get(&self, target: Target, kind: Kind, key: Key) -> Option<CallbackId> {
        self.lists
            .get(&(target, kind))?
            .iter()
            .find_map(|(&id, l)| (l.key == key).then_some(id))
    }
    pub fn add(
        &mut self,
        target: Target,
        kind: Kind,
        key: Key,
        once: bool,
    ) -> Result<CallbackId, ErrorCode> {
        if let Some(id) = self.get(target, kind.clone(), key) {
            return Ok(id);
        }
        let id = CallbackId(self.allocate()?);
        self.lists
            .entry((target, kind))
            .or_default()
            .insert(id, Listener { key, once });
        Ok(id)
    }
    pub fn remove(&mut self, target: Target, kind: Kind, key: Key) -> Option<CallbackId> {
        let id = self.get(target, kind.clone(), key)?;
        self.unlink(target, kind, id);
        Some(id)
    }
    // The caller already owns the id for explicit removal and once. Only
    // target destruction needs the deferred release queue.
    fn unlink(&mut self, target: Target, kind: Kind, id: CallbackId) {
        let key = (target, kind);
        let list = self.lists.get_mut(&key).unwrap();
        list.remove(&id);
        if list.is_empty() {
            self.lists.remove(&key);
        }
    }
    fn discard(&mut self, mut remove: impl FnMut(Target, &HashMap<u64, u64>) -> bool) {
        self.lists.retain(|&(target, _), list| {
            if !remove(target, &self.objects) {
                return true;
            }
            self.retired.extend(list.keys().copied());
            false
        });
    }
    pub fn release_object(&mut self, id: u64) {
        self.objects.remove(&id);
        self.discard(|target, _| target == Target::Object(id));
    }
    pub fn sweep(&mut self, nodes: &HashMap<u64, crate::dom::Node>) {
        self.discard(|target, _| matches!(target,Target::Node(node) if !nodes.contains_key(&node)));
    }
    pub fn close(&mut self, realm: u64, nodes: &HashMap<u64, crate::dom::Node>) {
        self.objects.retain(|_, owner| *owner != realm);
        self.discard(|target, objects| match target {
            Target::Window(id) => id == realm,
            Target::Object(id) => !objects.contains_key(&id),
            Target::Node(id) => nodes
                .get(&id)
                .and_then(|n| nodes.get(&n.document))
                .is_none_or(|doc| doc.realm == realm),
        });
    }
}

#[cfg(test)]
mod tests;
