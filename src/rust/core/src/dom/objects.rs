//! SameObject keys identify the producer, not necessarily a strong reference.
//! Live views pin their roots. DOMImplementation only needs its creation Realm.
use super::{Dom, Node, Result};
use crate::{Receiver, WebOperation, WebResult, error::ErrorCode};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum View {
    Implementation,
    ClassList,
    ChildNodes,
    Children,
}
#[derive(Default)]
pub(super) struct Objects {
    ids: HashMap<(u64, View), u64>,
    entries: HashMap<u64, Entry>,
}
struct Entry {
    key: (u64, View),
    state: State,
    pins: usize,
}
#[derive(Clone, Copy)]
enum State {
    Live { root: u64, brand: Receiver },
    Implementation { realm: u64 },
}
impl Objects {
    pub(super) fn sweep(&mut self, nodes: &HashMap<u64, Node>) {
        self.entries
            .retain(|_, entry| entry.pins != 0 || nodes.contains_key(&entry.key.0));
        self.ids.retain(|_, id| self.entries.contains_key(id));
    }
}
impl Dom {
    pub(super) fn live_children(&mut self, root: u64, elements: bool) -> Result<WebResult> {
        let node = self.node(root)?;
        if elements && !matches!(node.kind, 1 | 9) {
            return Err(ErrorCode::InvalidArgument as i32);
        }
        self.same_object(
            root,
            if elements {
                View::Children
            } else {
                View::ChildNodes
            },
        )
    }
    pub(super) fn object_root(&self, id: u64, kind: View) -> Result<u64> {
        self.objects
            .entries
            .get(&id)
            .filter(|entry| entry.key.1 == kind)
            .map(|entry| entry.key.0)
            .ok_or(ErrorCode::UnknownObject as i32)
    }
    pub(super) fn implementation_realm(&self, id: u64) -> Result<u64> {
        match self.objects.entries.get(&id).map(|e| e.state) {
            Some(State::Implementation { realm }) => Ok(realm),
            _ => Err(ErrorCode::UnknownObject as i32),
        }
    }
    pub(super) fn same_object(&mut self, root: u64, kind: View) -> Result<WebResult> {
        let realm = self.node(root)?.realm;
        let key = (root, kind);
        let id = self.objects.ids.entry(key).or_insert_with(|| {
            self.next = self.next.checked_add(1).expect("object ID exhausted");
            self.objects.entries.insert(
                self.next,
                Entry {
                    key,
                    state: match kind {
                        View::Implementation => State::Implementation { realm },
                        View::ClassList => State::Live {
                            root,
                            brand: Receiver::DOMTokenList,
                        },
                        View::ChildNodes => State::Live {
                            root,
                            brand: Receiver::NodeList,
                        },
                        View::Children => State::Live {
                            root,
                            brand: Receiver::HTMLCollection,
                        },
                    },
                    pins: 0,
                },
            );
            self.next
        });
        Ok(WebResult::Native(*id))
    }
    pub(super) fn retain_object(&mut self, id: u64) -> Result<(u64, Receiver)> {
        let (realm, brand) = match self.objects.entries.get(&id).map(|e| e.state) {
            Some(State::Implementation { realm }) => (realm, Receiver::DOMImplementation),
            Some(State::Live { root, brand }) => {
                let realm = self.node(root)?.realm;
                self.retain(root)?;
                (realm, brand)
            }
            None => {
                let node = self.node(id)?;
                let result = (node.realm, node.interface());
                self.retain(id)?;
                return Ok(result);
            }
        };
        if let Some(entry) = self.objects.entries.get_mut(&id) {
            entry.pins += 1;
        }
        Ok((realm, brand))
    }
    pub(super) fn release_object(&mut self, id: u64) -> Result<()> {
        let Some(entry) = self.objects.entries.get_mut(&id) else {
            return self.release(id);
        };
        entry.pins = entry
            .pins
            .checked_sub(1)
            .ok_or(ErrorCode::UnknownObject as i32)?;
        let state = entry.state;
        if entry.pins == 0 {
            self.objects.ids.remove(&entry.key);
            self.objects.entries.remove(&id);
        }
        match state {
            State::Live { root, .. } => self.release(root),
            State::Implementation { .. } => Ok(()),
        }
    }
    pub(super) fn collection_call(&self, id: u64, op: WebOperation<'_>) -> Result<WebResult> {
        let &Entry {
            key: (root, view), ..
        } = self
            .objects
            .entries
            .get(&id)
            .ok_or(ErrorCode::UnknownObject as i32)?;
        if !matches!(view, View::ChildNodes | View::Children) {
            return Err(ErrorCode::InvalidArgument as i32);
        }
        let children = &self.node(root)?.children;
        let mut members = children
            .iter()
            .copied()
            .filter(|id| view == View::ChildNodes || self.nodes[id].kind == 1);
        Ok(match op {
            WebOperation::CollectionLength => WebResult::Integer(if view == View::ChildNodes {
                children.len()
            } else {
                members.count()
            } as i32),
            WebOperation::CollectionItem(i) => WebResult::node(
                if view == View::ChildNodes {
                    children.get(i as usize).copied()
                } else {
                    members.nth(i as usize)
                }
                .unwrap_or_default(),
            ),
            WebOperation::NamedItem(key) if view == View::Children => WebResult::node(
                members
                    .find(|id| {
                        let attrs = &self.nodes[id].attrs;
                        !key.is_empty()
                            && ["id", "name"]
                                .iter()
                                .any(|&k| attrs.get(k).is_some_and(|v| v == key))
                    })
                    .unwrap_or_default(),
            ),
            _ => return Err(ErrorCode::InvalidArgument as i32),
        })
    }
}
