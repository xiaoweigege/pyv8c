//! Browsing contexts and document replacement. A Realm is unique for the life
//! of the runtime; a container node may be removed and attached many times.
mod command;
mod policy;
use crate::{dom::Dom, error::ErrorCode, loading::Documents};
pub(crate) use command::Command;
pub(crate) use policy::Origin;
use policy::{Destination, Policy};
use std::collections::HashMap;
type Result<T> = std::result::Result<T, ErrorCode>;
const STALE: ErrorCode = ErrorCode::StaleDocument;

pub(crate) struct Document {
    pub url: String,
    pub base: String,
    pub scripts: bool,
    sandboxed_origin: bool,
    pub body: Vec<u8>,
}
struct Context {
    node: u64,
    parent: u64,
    dom_parent: u64,
    top: u64,
    children: Vec<u64>,
    document: Document,
    pending: Option<Navigation>,
}
struct Navigation {
    sequence: u64,
    deadline: u64,
    phase: Phase,
}
enum Phase {
    Fetching,
    Queued(Destination),
    Committing(Document, bool),
}
#[derive(Default)]
pub(crate) struct Tree {
    next: u64,
    contexts: HashMap<u64, Context>,
    containers: HashMap<u64, u64>,
}
#[derive(Default, Debug, PartialEq)]
pub(crate) enum Decision {
    #[default]
    Ignore,
    Create(Origin),
    Load,
    Fetch(String, String),
    Queue,
    Commit(Origin),
    Notify,
    Keep,
    RetireFrame,
}
#[derive(Default)]
pub(crate) struct Plan {
    pub cancel: u64,
    pub decision: Decision,
    pub realm: u64,
    pub parent: u64,
    pub node: u64,
    pub top: u64,
    pub sequence: u64,
    pub deadline: u64,
    pub children: Vec<u64>,
}
pub(crate) enum FrameUpdate {
    Retire(Plan),
    Create(Plan),
    Publish(u64),
    Start(u64),
}
impl Context {
    fn new(node: u64, parent: u64, dom_parent: u64, top: u64, document: Document) -> Self {
        Self {
            node,
            parent,
            dom_parent,
            top,
            children: vec![],
            pending: None,
            document,
        }
    }
    fn plan(&self, realm: u64, decision: Decision) -> Plan {
        Plan {
            cancel: 0,
            realm,
            node: self.node,
            parent: self.parent,
            top: self.top,
            decision,
            sequence: self.pending.as_ref().map_or(0, |n| n.sequence),
            deadline: self.pending.as_ref().map_or(0, |n| n.deadline),
            children: vec![],
        }
    }
}
impl Tree {
    pub fn root(&mut self, realm: u64) {
        self.contexts
            .entry(realm)
            .or_insert_with(|| Context::new(0, 0, 0, realm, Policy::root().blank()));
    }
    pub fn document(&mut self, realm: u64) -> Result<&mut Document> {
        Ok(&mut self.contexts.get_mut(&realm).ok_or(STALE)?.document)
    }
    pub fn lookup(&self, node: u64) -> Plan {
        self.containers
            .get(&node)
            .map(|&realm| self.contexts[&realm].plan(realm, Decision::Ignore))
            .unwrap_or_default()
    }
    pub fn is_attached(&self, node: u64) -> bool {
        self.containers.contains_key(&node)
    }
    pub fn container_parent(&self, node: u64) -> u64 {
        self.containers
            .get(&node)
            .and_then(|realm| self.contexts.get(realm))
            .map_or(0, |context| context.dom_parent)
    }
    pub fn retire_frame(&self, node: u64) -> Plan {
        let mut plan = self.lookup(node);
        if plan.realm != 0 {
            plan.decision = Decision::RetireFrame;
        }
        plan
    }
    pub fn prepare_child_candidate(&self, dom: &Dom, parent: u64, node: u64) -> Result<Plan> {
        if !dom.connected(node) {
            return Ok(Plan::default());
        }
        let mut at = parent;
        for _ in 0..32 {
            let context = self.contexts.get(&at).ok_or(STALE)?;
            if context.parent == 0 {
                return Ok(Plan {
                    parent,
                    node,
                    top: at,
                    decision: Decision::Create(
                        Policy::child(
                            parent,
                            &self.contexts[&parent].document,
                            dom.node(node).map_err(|_| STALE)?,
                        )
                        .initial_origin(),
                    ),
                    ..Default::default()
                });
            }
            at = context.parent;
        }
        Ok(Plan::default())
    }
    pub fn reorder_children(&mut self, dom: &Dom, parent: u64) {
        let Some(context) = self.contexts.get(&parent) else {
            return;
        };
        let attached: std::collections::HashSet<u64> = self.containers.keys().copied().collect();
        let mut children: Vec<(usize, u64)> = context
            .children
            .iter()
            .copied()
            .map(|node| {
                (
                    dom.frame_position(parent, node, |id| attached.contains(&id))
                        .unwrap_or(usize::MAX),
                    node,
                )
            })
            .collect();
        children.sort_by_key(|(position, _)| *position);
        if let Some(context) = self.contexts.get_mut(&parent) {
            context.children = children.into_iter().map(|(_, node)| node).collect();
        }
    }
    pub fn children(&self, realm: u64) -> &[u64] {
        self.contexts.get(&realm).map_or(&[], |c| &c.children)
    }
    pub fn child_realms(&self, realm: u64) -> Vec<u64> {
        self.children(realm)
            .iter()
            .map(|node| self.containers[node])
            .collect()
    }

    /// Returns child frames in post-order so the host can retire descendants
    /// before their owning Realm. The tree remains unchanged until the host
    /// acknowledges each detach.
    fn retire_order_from(&self, roots: &[u64]) -> Vec<(u64, u64)> {
        fn visit(tree: &Tree, realm: u64, out: &mut Vec<(u64, u64)>) {
            for &node in tree.children(realm) {
                if let Some(&child) = tree.containers.get(&node) {
                    visit(tree, child, out);
                    out.push((node, child));
                }
            }
        }
        let mut out = Vec::new();
        for root in roots {
            visit(self, *root, &mut out);
        }
        out
    }
    pub fn retire_children_order(&self, realm: u64) -> Vec<(u64, u64)> {
        self.retire_order_from(&[realm])
    }
    pub fn attach(&mut self, dom: &Dom, parent: u64, node: u64, realm: u64) -> Result<Plan> {
        if self.containers.contains_key(&node) || self.contexts.contains_key(&realm) {
            return Err(STALE);
        }
        let position = dom
            .frame_position(parent, node, |id| self.containers.contains_key(&id))
            .ok_or(STALE)?;
        let owner = self.contexts.get_mut(&parent).ok_or(STALE)?;
        let policy = Policy::child(parent, &owner.document, dom.node(node).map_err(|_| STALE)?);
        let dom_parent = dom.node(node).map_err(|_| STALE)?.parent;
        let child = Context::new(node, parent, dom_parent, owner.top, policy.blank());
        owner
            .children
            .insert(position.min(owner.children.len()), node);
        let plan = child.plan(realm, Decision::Ignore);
        self.contexts.insert(realm, child);
        self.containers.insert(node, realm);
        Ok(plan)
    }
    pub fn detach(&mut self, docs: &mut Documents, realm: u64) -> Result<()> {
        if self
            .contexts
            .get(&realm)
            .is_some_and(|c| !c.children.is_empty())
        {
            return Err(STALE);
        }
        if let Some(c) = self.contexts.remove(&realm)
            && c.node != 0
        {
            self.containers.remove(&c.node);
            if let Some(parent) = self.contexts.get_mut(&c.parent) {
                parent.children.retain(|&id| id != c.node);
            }
            docs.frame(c.parent, c.node, false);
        }
        Ok(())
    }
    fn start(
        &mut self,
        realm: u64,
        deadline: u64,
        phase: Phase,
        decision: Decision,
    ) -> Result<Plan> {
        self.next = self.next.checked_add(1).ok_or(ErrorCode::Overflow)?;
        let c = self.contexts.get_mut(&realm).ok_or(STALE)?;
        c.pending = Some(Navigation {
            sequence: self.next,
            deadline,
            phase,
        });
        Ok(c.plan(realm, decision))
    }
    pub fn abort(&mut self, docs: &mut Documents, realm: u64, sequence: u64) -> Result<Plan> {
        let c = self.contexts.get_mut(&realm).ok_or(STALE)?;
        c.pending
            .take_if(|nav| nav.sequence == sequence)
            .ok_or(STALE)?;
        if c.node != 0 {
            docs.frame(c.parent, c.node, false);
        }
        Ok(c.plan(realm, Decision::Ignore))
    }
    pub fn reset(&mut self, realm: u64) -> Result<Plan> {
        if self.contexts.get(&realm).ok_or(STALE)?.parent != 0 {
            return Err(STALE);
        }
        self.start(realm, 0, Phase::Queued(Destination::Reset), Decision::Queue)
    }
    pub fn navigate(&mut self, realm: u64, url: &str, deadline: u64) -> Result<Plan> {
        if self.contexts.get(&realm).ok_or(STALE)?.parent != 0 {
            return Err(STALE);
        }
        if url == "about:blank" {
            return self.start(
                realm,
                deadline,
                Phase::Queued(Destination::Blank),
                Decision::Queue,
            );
        }
        let address = policy::resolve(url, "").ok_or(ErrorCode::InvalidArgument)?;
        self.start(
            realm,
            deadline,
            Phase::Fetching,
            Decision::Fetch(address, String::new()),
        )
    }
    pub fn frame(
        &mut self,
        dom: &Dom,
        docs: &mut Documents,
        node: u64,
        attribute: Option<&str>,
    ) -> Result<Plan> {
        let realm = *self.containers.get(&node).ok_or(STALE)?;
        let c = &self.contexts[&realm];
        let parent = c.parent;
        let owner = &self.contexts[&parent];
        let element = dom.node(node).map_err(|_| STALE)?;
        let attrs = &element.attrs;
        if let Some(key) = attribute
            && !key.eq_ignore_ascii_case("srcdoc")
            && (!key.eq_ignore_ascii_case("src") || attrs.contains_key("srcdoc"))
        {
            return Ok(Plan::default());
        }
        let deadline = docs.loads.get(&parent).map_or(0, |l| l.deadline);
        let dest = if let Some(html) = attrs.get("srcdoc") {
            Destination::Inline(String::from_utf16_lossy(html).into_bytes())
        } else {
            let raw = attrs
                .get("src")
                .map(|v| String::from_utf16_lossy(v))
                .unwrap_or_default();
            if raw.is_empty() || raw == "about:blank" {
                if attribute.is_none() && !attrs.contains_key("sandbox") {
                    return Ok(c.plan(realm, Decision::Notify));
                }
                Destination::Blank
            } else {
                let base = &owner.document.base;
                if let Some(url) = policy::resolve(&raw, base) {
                    let mut at = parent;
                    while at != 0 && self.contexts[&at].document.url != url {
                        at = self.contexts[&at].parent;
                    }
                    if at == 0 {
                        docs.frame(parent, node, true);
                        return self.start(
                            realm,
                            deadline,
                            Phase::Fetching,
                            Decision::Fetch(url, base.clone()),
                        );
                    }
                }
                Destination::Failed
            }
        };
        docs.frame(parent, node, true);
        self.start(realm, deadline, Phase::Queued(dest), Decision::Queue)
    }
    pub fn response(
        &mut self,
        docs: &mut Documents,
        realm: u64,
        sequence: u64,
        response: Response<'_>,
    ) -> Result<Plan> {
        let c = self.contexts.get_mut(&realm).ok_or(STALE)?;
        let nav = c
            .pending
            .as_mut()
            .filter(|n| n.sequence == sequence && matches!(n.phase, Phase::Fetching))
            .ok_or(STALE)?;
        if matches!(response.status, 204 | 205) {
            c.pending = None;
            docs.frame(c.parent, c.node, false);
            return Ok(c.plan(realm, Decision::Keep));
        }
        let dest = if response.status == 0 || (c.parent != 0 && policy::blocked(response.headers)) {
            Destination::Failed
        } else {
            Destination::Network(response.url.to_owned(), response.body.to_vec())
        };
        nav.phase = Phase::Queued(dest);
        Ok(c.plan(realm, Decision::Queue))
    }
    pub fn commit(&mut self, dom: &Dom, realm: u64, sequence: u64, now: u64) -> Result<Plan> {
        let c = self.contexts.get(&realm).ok_or(STALE)?;
        let nav = c
            .pending
            .as_ref()
            .filter(|n| n.sequence == sequence)
            .ok_or(STALE)?;
        if nav.deadline != 0 && now >= nav.deadline {
            self.contexts.get_mut(&realm).unwrap().pending = None;
            return Err(ErrorCode::TimedOut);
        }
        let policy = if c.parent == 0 {
            Policy::root()
        } else {
            Policy::child(
                c.parent,
                &self.contexts[&c.parent].document,
                dom.node(c.node).map_err(|_| STALE)?,
            )
        };
        let c = self.contexts.get_mut(&realm).unwrap();
        let mut nav = c.pending.take().unwrap();
        let Phase::Queued(destination) = nav.phase else {
            c.pending = Some(nav);
            return Err(STALE);
        };
        let load = !matches!(destination, Destination::Reset);
        let (document, origin) = policy.apply(destination)?;
        nav.phase = Phase::Committing(document, load);
        c.pending = Some(nav);
        Ok(c.plan(realm, Decision::Commit(origin)))
    }
    pub fn replace(&mut self, realm: u64, sequence: u64, next: u64) -> Result<Plan> {
        let c = self.contexts.get(&realm).ok_or(STALE)?;
        if !c.children.is_empty()
            || self.contexts.contains_key(&next)
            || !c
                .pending
                .as_ref()
                .is_some_and(|n| n.sequence == sequence && matches!(n.phase, Phase::Committing(..)))
        {
            return Err(STALE);
        }
        let mut c = self.contexts.remove(&realm).unwrap();
        let Phase::Committing(doc, load) = c.pending.take().unwrap().phase else {
            unreachable!()
        };
        c.document = doc;
        if c.node != 0 {
            self.containers.insert(c.node, next);
        } else {
            c.top = next;
        }
        let plan = c.plan(
            next,
            if load {
                Decision::Load
            } else {
                Decision::Ignore
            },
        );
        self.contexts.insert(next, c);
        Ok(plan)
    }
    pub fn loaded(&self, docs: &mut Documents, realm: u64, success: bool) -> Plan {
        let Some(c) = self.contexts.get(&realm) else {
            return Plan::default();
        };
        if c.node == 0 || c.pending.is_some() {
            return Plan::default();
        }
        docs.frame(c.parent, c.node, false);
        c.plan(
            realm,
            if success {
                Decision::Notify
            } else {
                Decision::Ignore
            },
        )
    }
}
pub(crate) struct Response<'a> {
    pub status: u32,
    pub url: &'a str,
    pub body: &'a [u8],
    pub headers: &'a [(&'a str, &'a str)],
}

#[cfg(test)]
mod tests;
