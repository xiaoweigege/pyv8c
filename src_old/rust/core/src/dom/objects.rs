//! SameObject keys identify the producer, not necessarily a strong reference.
//! Live views pin their roots. DOMImplementation only needs its creation Realm.
use super::{Dom, Node, Result};
use crate::{Receiver, WebOperation, WebResult, error::ErrorCode};
use std::{any::Any, collections::HashMap};

/// Owned Web objects have a creation Realm, but no backing DOM node.
pub(crate) trait NativeObject: Any + Send + Sync {
    const BRAND: Receiver;
}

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
    key: Option<(u64, View)>,
    state: State,
    pins: usize,
}
enum State {
    Owned {
        realm: u64,
        brand: Receiver,
        value: Box<dyn Any + Send + Sync>,
    },
    Live {
        root: u64,
        brand: Receiver,
    },
    Implementation {
        realm: u64,
    },
}
impl Objects {
    pub(super) fn sweep(&mut self, nodes: &HashMap<u64, Node>) {
        self.entries.retain(|_, entry| {
            entry.pins != 0 || entry.key.is_some_and(|(root, _)| nodes.contains_key(&root))
        });
        self.ids.retain(|_, id| self.entries.contains_key(id));
    }
}
impl Dom {
    // The caller wraps the returned ID synchronously. ObjectRegistry takes
    // the first pin and rolls it back if V8 cannot create the wrapper.
    pub(crate) fn register_native<T: NativeObject>(
        &mut self,
        realm: u64,
        value: T,
    ) -> std::result::Result<u64, ErrorCode> {
        self.active_document(realm)
            .ok_or(ErrorCode::StaleDocument)?;
        self.next = self.next.checked_add(1).ok_or(ErrorCode::Overflow)?;
        self.objects.entries.insert(
            self.next,
            Entry {
                key: None,
                state: State::Owned {
                    realm,
                    brand: T::BRAND,
                    value: Box::new(value),
                },
                pins: 0,
            },
        );
        Ok(self.next)
    }
    pub(super) fn native<T: NativeObject>(&self, id: u64) -> Result<&T> {
        match self.objects.entries.get(&id).map(|e| &e.state) {
            Some(State::Owned { value, .. }) => value
                .downcast_ref()
                .ok_or(ErrorCode::InvalidArgument as i32),
            _ => Err(ErrorCode::UnknownObject as i32),
        }
    }
    pub(crate) fn native_mut<T: NativeObject>(
        &mut self,
        id: u64,
    ) -> std::result::Result<&mut T, ErrorCode> {
        match self.objects.entries.get_mut(&id).map(|e| &mut e.state) {
            Some(State::Owned { value, .. }) => {
                value.downcast_mut().ok_or(ErrorCode::InvalidArgument)
            }
            _ => Err(ErrorCode::UnknownObject),
        }
    }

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
            .and_then(|entry| entry.key)
            .filter(|(_, view)| *view == kind)
            .map(|(root, _)| root)
            .ok_or(ErrorCode::UnknownObject as i32)
    }
    pub(super) fn implementation_realm(&self, id: u64) -> Result<u64> {
        match self.objects.entries.get(&id).map(|e| &e.state) {
            Some(State::Implementation { realm }) => Ok(*realm),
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
                    key: Some(key),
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
        let (realm, brand) = match self.objects.entries.get(&id).map(|e| &e.state) {
            Some(State::Implementation { realm }) => (*realm, Receiver::DOMImplementation),
            Some(State::Owned { realm, brand, .. }) => (*realm, *brand),
            Some(State::Live { root, brand }) => {
                let (root, brand) = (*root, *brand);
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
        let root = match entry.state {
            State::Live { root, .. } => Some(root),
            _ => None,
        };
        if entry.pins == 0 {
            if let Some(key) = entry.key {
                self.objects.ids.remove(&key);
            }
            self.objects.entries.remove(&id);
        }
        if let Some(root) = root {
            self.release(root)?;
        }
        Ok(())
    }
    pub(super) fn collection_call(&self, id: u64, op: WebOperation<'_>) -> Result<WebResult> {
        let (root, view) = self
            .objects
            .entries
            .get(&id)
            .and_then(|entry| entry.key)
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
            WebOperation::CollectionNames if view == View::Children => {
                let mut seen = std::collections::HashSet::new();
                let mut keys = Vec::new();
                for id in members {
                    let attrs = &self.nodes[&id].attrs;
                    for value in ["id", "name"].iter().filter_map(|&key| attrs.get(key)) {
                        if !value.is_empty() && seen.insert(value) {
                            keys.push(WebResult::String(value.clone()));
                        }
                    }
                }
                WebResult::Array(keys)
            }
            WebOperation::NamedItem(key) if view == View::Children => {
                // A later id outranks an earlier name. Within each group use tree order.
                let found = ["id", "name"].into_iter().find_map(|attr| {
                    members.clone().find(|id| {
                        !key.is_empty() && self.nodes[id].attrs.get(attr).is_some_and(|v| v == key)
                    })
                });
                WebResult::node(found.unwrap_or_default())
            }
            _ => return Err(ErrorCode::InvalidArgument as i32),
        })
    }
}
