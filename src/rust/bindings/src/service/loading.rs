//! The parser, resource queues and navigation barriers stay in Rust.
//! Each engine action ends the Rust borrow before entering JavaScript.
mod frames;
mod scripts;
mod steps;
use super::{Kind, Output, Services, Session, Snapshot, Value};
use frames::{Child, Mount};
use pyv8c_web::{
    http::resolve,
    tree::{NodeId, Parser, ResourceChange},
};
use scripts::Scripts;
use std::collections::{HashMap, VecDeque};
use steps::{Operation, Run};

type Realm = u32;
type Ticket = u64;
#[derive(Default)]
pub(crate) struct Loading {
    documents: HashMap<Realm, Document>,
    frames: HashMap<NodeId, Child>,
    mounting: Option<Mount>,
    changes: Vec<ResourceChange>,
    runs: HashMap<u64, Run>,
    pub(crate) outgoing: Vec<(Ticket, Vec<u8>)>,
    requests: HashMap<Ticket, (Realm, Destination)>,
    pub(crate) last: Realm,
}
enum Destination {
    Script,
    Frame(NodeId),
}
#[derive(PartialEq, Eq)]
enum Phase {
    Parsing,
    Deferred,
    Children,
    // No parser continuation. The mounted document may still acquire new
    // dynamic scripts and frames after completion or navigation cancellation.
    Idle,
}
struct Document {
    node: NodeId,
    parent: Option<(Realm, NodeId)>,
    root: Realm,
    token: Realm,
    origin: String,
    referrer: String,
    allow_scripts: bool,
    parser: Option<Parser>,
    phase: Phase,
    scripts: Scripts,
    current: Vec<NodeId>,
    commits: VecDeque<(NodeId, Ticket, Option<Snapshot>)>,
    notify: bool,
}
impl Services {
    pub(super) fn collect_resources(&mut self) -> bool {
        self.loading.changes = self.tree.take_resource_changes();
        !self.loading.changes.is_empty()
    }
    pub(super) fn mount(&mut self, realm: Realm, snapshot: Option<Snapshot>) -> Option<NodeId> {
        let (snapshot, parent) = if let Some(snapshot) = snapshot {
            (snapshot, None)
        } else {
            let mount = self.loading.mounting.take()?;
            (mount.snapshot, Some((mount.parent, mount.node)))
        };
        let url = snapshot.url.clone();
        let mut origin = resolve(&url, None).ok()?.origin().ascii_serialization();
        let mut referrer = url.clone();
        let mut root = realm;
        let mut allow_scripts = true;
        let mut inherited = None;
        let mut opaque = false;
        if let Some((owner, frame)) = parent {
            let doc = self.loading.documents.get(&owner)?;
            root = doc.root;
            allow_scripts = doc.allow_scripts;
            if let Some(sandbox) = self.tree[frame].attr("sandbox") {
                let allows = |s: &str| {
                    sandbox
                        .split_ascii_whitespace()
                        .any(|v| v.eq_ignore_ascii_case(s))
                };
                allow_scripts &= allows("allow-scripts");
                opaque = !allows("allow-same-origin");
            }
            if matches!(url.as_str(), "about:blank" | "about:srcdoc") {
                origin.clone_from(&doc.origin);
                referrer.clone_from(&doc.referrer);
                inherited = Some((doc.token, self.tree.base_uri(doc.node)));
            }
        }
        let token = if opaque {
            origin = "null".into();
            realm
        } else if let Some((token, _)) = &inherited {
            *token
        } else {
            self.loading
                .documents
                .values()
                .find(|d| d.root == root && origin != "null" && d.origin == origin)
                .map_or(realm, |d| d.token)
        };
        let initial = snapshot.initial;
        let (node, parser, phase) = if initial {
            let node = self.tree.mount(snapshot);
            self.tree.ready(node, 2)?;
            (node, None, Phase::Idle)
        } else {
            let (node, parser) = self.tree.begin_mount(snapshot);
            (node, Some(parser), Phase::Parsing)
        };
        if let Some((_, base)) = inherited {
            self.tree.set_fallback_base(node, base);
        }
        if let Some((owner, frame)) = parent {
            self.loading.frames.insert(
                frame,
                Child {
                    parent: owner,
                    active: realm,
                    ticket: None,
                    waiting: !initial,
                },
            );
        }
        self.loading.documents.insert(
            realm,
            Document {
                node,
                parent,
                root,
                token,
                origin,
                referrer,
                allow_scripts,
                parser,
                phase,
                scripts: Default::default(),
                current: vec![],
                commits: VecDeque::new(),
                notify: false,
            },
        );
        Some(node)
    }
}
impl Loading {
    pub(crate) fn root(&self, realm: Realm) -> Realm {
        self.documents.get(&realm).map_or(realm, |d| d.root)
    }
    pub(crate) fn origin(&self, realm: Realm) -> Option<&str> {
        let doc = self.documents.get(&realm)?;
        Some(if doc.origin == "null" {
            "null"
        } else {
            &doc.referrer
        })
    }
    fn owner(&self, node: NodeId) -> Option<Realm> {
        self.documents
            .iter()
            .find_map(|(&realm, d)| (d.node == node).then_some(realm))
    }
    fn waiting(&self, realm: Realm) -> bool {
        self.frames
            .values()
            .any(|child| child.parent == realm && child.waiting)
    }
    pub(crate) fn runnable(&self, realm: Realm) -> bool {
        let Some(doc) = self.documents.get(&realm) else {
            return false;
        };
        !doc.commits.is_empty()
            || doc.scripts.available()
            || match doc.phase {
                Phase::Parsing => doc.scripts.unblocked(),
                Phase::Deferred => doc.scripts.deferred_ready(),
                Phase::Children => doc.scripts.empty() && !self.waiting(realm),
                _ => false,
            }
    }
    pub(crate) fn take_success(&mut self, root: Realm) -> bool {
        self.documents
            .get_mut(&root)
            .is_some_and(|doc| std::mem::take(&mut doc.notify))
    }
    fn cancel(&mut self, ticket: Ticket) {
        if self.requests.remove(&ticket).is_none() {
            return;
        }
        if let Some(index) = self.outgoing.iter().position(|(id, _)| *id == ticket) {
            self.outgoing.remove(index);
        } else {
            self.outgoing.push((ticket, Vec::new()));
        }
    }
    fn stop_requests(&mut self, realm: Realm) {
        let ids = self
            .requests
            .iter()
            .filter_map(|(&id, &(owner, _))| (owner == realm).then_some(id))
            .collect::<Vec<_>>();
        for id in ids {
            self.cancel(id);
        }
    }
    pub(crate) fn retire(&mut self, realm: Realm) {
        let Some(doc) = self.documents.remove(&realm) else {
            return;
        };
        if let Some((_, frame)) = doc.parent {
            self.stop_requests(realm);
            if self
                .frames
                .get(&frame)
                .is_some_and(|child| child.active == realm)
            {
                self.frames.remove(&frame);
            }
        } else {
            self.outgoing.clear();
            self.requests.retain(|_, (id, _)| *id != realm);
        }
    }
    pub(crate) fn complete(&mut self, ticket: Ticket, meta: &[u8], body: &[u8]) -> bool {
        let Some((realm, destination)) = self.requests.remove(&ticket) else {
            return false;
        };
        let Some(doc) = self.documents.get_mut(&realm) else {
            return true;
        };
        #[derive(serde::Deserialize)]
        struct Meta {
            status: u16,
            url: String,
        }
        let response = serde_json::from_slice::<Meta>(meta).ok();
        match destination {
            Destination::Script => {
                let script = response
                    .filter(|m| (200..300).contains(&m.status))
                    .map(|m| {
                        (
                            m.url,
                            String::from_utf8_lossy(
                                body.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(body),
                            )
                            .into_owned(),
                        )
                    });
                doc.scripts.complete(ticket, script);
            }
            Destination::Frame(node) => {
                let snapshot = response
                    .and_then(|_| serde_json::from_slice::<Snapshot>(body).ok())
                    .filter(Snapshot::is_valid);
                doc.commits.push_back((node, ticket, snapshot));
            }
        }
        true
    }
}
#[unsafe(no_mangle)]
extern "C" fn bindings_cancel_load(session: &mut Session, root: Realm, realm: Realm) -> bool {
    let load = &mut session.services.loading;
    if load.root(realm) != root {
        return false;
    }
    load.stop_requests(realm);
    for child in load
        .frames
        .values_mut()
        .filter(|child| child.parent == realm)
    {
        child.waiting = false;
        child.ticket = None;
    }
    if let Some(d) = load.documents.get_mut(&realm) {
        d.phase = Phase::Idle;
        d.notify = false;
        d.scripts = Scripts::default();
        d.parser = None;
        d.commits.clear();
    }
    true
}
