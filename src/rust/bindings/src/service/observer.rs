//! Match mutations before detached roots are reclaimed. Record fields live in
//! Rust. Object links keep their referenced wrappers alive only as long as V8
//! can still reach the queue, a delivered record or a returned static list.
use super::{Kind, Output, Session, Value, graph::Edge};
use crate::diagnostics::{Reporter, runtime_log};
use crate::events::{Kind as Effect, Output as Action};
use pyv8c_web::{
    Object,
    observers::{Cleanup, Observers, Options},
    tree::{Collection, Mutation, MutationKind, NodeId},
};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct State {
    pub observers: Observers,
    pub records: HashMap<u64, Record>,
    ids: Vec<u64>,
    releases: Vec<Release>,
}

#[repr(u32)]
enum Unpin {
    Records,
    Target,
    Callback,
}

#[repr(C)]
struct Release {
    observer: u64,
    target: u64,
    kind: Unpin,
}
const _: () = assert!(size_of::<Release>() == 24);

impl super::Services {
    fn unpin(&mut self, cleanup: impl IntoIterator<Item = Cleanup>, queue_document: u64) -> Action {
        let releases = &mut self.mutations.releases;
        releases.clear();
        for Cleanup {
            observer,
            targets,
            release_callback,
        } in cleanup
        {
            releases.push(Release {
                observer,
                target: 0,
                kind: Unpin::Records,
            });
            for node in targets {
                if let Some(&target) = self.graph.pins.get(&node) {
                    releases.push(Release {
                        observer,
                        target,
                        kind: Unpin::Target,
                    });
                }
            }
            if release_callback {
                releases.push(Release {
                    observer,
                    target: queue_document,
                    kind: Unpin::Callback,
                });
            }
        }
        self.tree
            .set_collecting(self.mutations.observers.collecting());
        Action::slice(Effect::Disconnect, releases)
    }
}

pub(super) struct Record {
    kind: &'static str,
    target: u64,
    added: u64,
    removed: u64,
    previous: Option<u64>,
    next: Option<u64>,
    name: Option<String>,
    old: Option<String>,
}

fn options(bits: u32, present: u32, mut text: &[u16]) -> Option<Options> {
    let field = |bit: u32| (present & (1 << bit) != 0).then_some(bits & (1 << bit) != 0);
    let mut names = Vec::new();
    while !text.is_empty() {
        let (prefix, rest) = text.split_at_checked(2)?;
        let length = usize::from(prefix[0]) | (usize::from(prefix[1]) << 16);
        let (name, rest) = rest.split_at_checked(length)?;
        names.push(String::from_utf16_lossy(name));
        text = rest;
    }
    Some(Options {
        filter: field(0).map(|_| names),
        attribute_old_value: field(1).unwrap_or(false),
        attributes: field(2).unwrap_or(field(0).is_some() || field(1).is_some()),
        character_data: field(3).unwrap_or(field(4).is_some()),
        character_data_old_value: field(4).unwrap_or(false),
        child_list: field(5).unwrap_or(false),
        subtree: field(6).unwrap_or(false),
    })
}

pub(crate) fn operation(
    session: &mut Session,
    key: &str,
    receiver: u64,
    argument: u64,
    bits: u32,
    present: u32,
    text: &[u16],
) -> Option<Action> {
    match key {
        "constructor" => {
            let realm = u32::try_from(argument).ok()?;
            session.timelines.get(&realm)?;
            let id = session.insert(Object::mutation_observer());
            // The owner shares one V8 queue with the entire frame tree. A
            // replacement top-level document starts a new notification epoch.
            let agent = session.services.loading.root(realm);
            session
                .services
                .mutations
                .observers
                .register(id, realm, agent);
            Some(Action::new(Effect::Observer, id))
        }
        "observe" => {
            let s = &mut session.services;
            let target = *s.graph.nodes.get(&argument)?;
            s.mutations
                .observers
                .observe(receiver, target, options(bits, present, text)?)?;
            s.tree.set_collecting(true);
            Some(Action::new(Effect::Watch, argument))
        }
        "disconnect" => {
            let services = &mut session.services;
            let cleanup = services.mutations.observers.disconnect(receiver);
            Some(services.unpin([cleanup], 0))
        }
        "takeRecords" => {
            let state = &mut session.services.mutations;
            state.ids = state.observers.take_records(receiver);
            Some(Action::slice(Effect::Take, &state.ids))
        }
        _ => None,
    }
}

impl Session {
    fn snapshot_list(&mut self, observer: u64, root: NodeId, nodes: &[NodeId]) -> Option<u64> {
        let pos = self.services.graph.links.len();
        let out = self.expose_collection(Collection::snapshot(root, nodes.to_vec()))?;
        self.services.graph.create(pos, &out, observer);
        Some(out.handle)
    }

    fn queue_record(
        &mut self,
        observer: u64,
        mutation: &Mutation,
        include_old: bool,
    ) -> Option<u64> {
        let target = self.expose(mutation.target)?.handle;
        let mut record = Record {
            kind: "childList",
            target,
            added: 0,
            removed: 0,
            previous: None,
            next: None,
            name: None,
            old: None,
        };
        let mut added = &[][..];
        let mut removed = &[][..];
        match &mutation.kind {
            MutationKind::ChildList {
                added: a,
                removed: r,
                previous,
                next,
            } => {
                added = a;
                removed = r;
                if let Some(node) = previous {
                    record.previous = Some(self.expose(*node)?.handle);
                }
                if let Some(node) = next {
                    record.next = Some(self.expose(*node)?.handle);
                }
            }
            MutationKind::Attributes { name, old_value } => {
                record.kind = "attributes";
                record.name = Some(name.clone());
                if include_old {
                    record.old.clone_from(old_value);
                }
            }
            MutationKind::CharacterData { old_value } => {
                record.kind = "characterData";
                if include_old {
                    record.old = Some(old_value.clone());
                }
            }
        }
        record.added = self.snapshot_list(observer, mutation.target, added)?;
        record.removed = self.snapshot_list(observer, mutation.target, removed)?;
        let id = self.insert(Object::mutation_record());
        let out = Output {
            handle: id,
            brand: self.class_id("MutationRecord")?,
            ..Default::default()
        };
        let graph = &mut self.services.graph;
        graph.create(graph.links.len(), &out, observer);
        for handle in [
            Some(target),
            record.previous,
            record.next,
            Some(record.added),
            Some(record.removed),
        ]
        .into_iter()
        .flatten()
        {
            graph.retain(id, handle, Edge::Retain);
        }
        let state = &mut self.services.mutations;
        state.observers.push_record(observer, id)?;
        state.records.insert(id, record);
        Some(id)
    }

    pub(super) fn collect_records(&mut self) -> Option<()> {
        for mutation in self.services.tree.take_mutations() {
            for delivery in self.services.mutations.observers.enqueue(&mutation) {
                let record = match delivery.record {
                    Some(old) => self.queue_record(delivery.observer, &mutation, old)?,
                    None => 0,
                };
                let document = self.timelines.get(&delivery.agent)?.window?.1;
                self.services
                    .graph
                    .notify(delivery.observer, record, document, delivery.enqueue);
            }
        }
        Some(())
    }

    pub(super) fn record_property(&mut self, id: u64, member: u32) -> Option<Output> {
        let key = self.name(member);
        let record = self.services.mutations.records.get(&id)?;
        let handle = match key {
            "type" => return self.output(Value::Text(record.kind.into())),
            "attributeName" => {
                return self.output(record.name.clone().map_or(Value::Null, Value::Text));
            }
            "attributeNamespace" => return self.output(Value::Null),
            "oldValue" => return self.output(record.old.clone().map_or(Value::Null, Value::Text)),
            "target" => Some(record.target),
            "previousSibling" => record.previous,
            "nextSibling" => record.next,
            "addedNodes" => Some(record.added),
            "removedNodes" => Some(record.removed),
            _ => return None,
        };
        let Some(handle) = handle else {
            return self.output(Value::Null);
        };
        Some(Output {
            kind: Kind::Object,
            handle,
            brand: self.class_id(self.objects.get(&handle)?.interface())?,
            ..Default::default()
        })
    }
}

// Slices are copied to local handles by the adapter before re-entering JS.
#[unsafe(no_mangle)]
extern "C" fn bindings_observer_batch(s: &mut Session, realm: u32, out: *mut Action) -> bool {
    let reporter = Reporter::for_session(s);
    crate::reply(out, || {
        let state = &mut s.services.mutations;
        state.ids = state.observers.begin(realm);
        runtime_log!(reporter, 0, "mutation_observer.batch", {"realm":realm,"observers":state.ids.len()});
        Some(Action::slice(Effect::Sequence, &state.ids))
    })
}

#[unsafe(no_mangle)]
extern "C" fn bindings_observer_deliver(s: &mut Session, observer: u64, out: *mut Action) -> bool {
    runtime_log!(Reporter::for_session(s), 0, "mutation_observer.deliver", {"observer":observer});
    crate::reply(out, || {
        let state = &mut s.services.mutations;
        state.ids = state.observers.deliver(observer);
        Some(if state.ids.is_empty() {
            Action::default()
        } else {
            Action::slice(Effect::Invoke, &state.ids)
        })
    })
}

#[unsafe(no_mangle)]
extern "C" fn bindings_observer_reset(
    s: &mut Session,
    realm: u32,
    retiring: bool,
    out: *mut Action,
) -> bool {
    crate::reply(out, || {
        // Do not retain the previous document's last delivery across a
        // cancellation or navigation. No slice is live on this entry.
        s.services.mutations.ids = Vec::new();
        s.services.mutations.releases = Vec::new();
        let agent = s.services.loading.root(realm);
        let document = s.timelines.get(&agent)?.window.map_or(0, |(_, doc)| doc);
        let cleanup = s.services.mutations.observers.reset(realm, agent, retiring);
        Some(s.services.unpin(cleanup, document))
    })
}
