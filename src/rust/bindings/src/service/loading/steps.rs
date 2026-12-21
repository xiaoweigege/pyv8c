//! Each synchronous DOM invocation gets a separate continuation. Reentrancy
//! cannot consume actions belonging to a suspended parser or outer listener.
use super::*;
use std::{
    ffi::CStr,
    panic::{AssertUnwindSafe, catch_unwind},
};

pub(super) enum Operation {
    Discover(ResourceChange, bool),
    Navigate(Realm, NodeId, bool),
    Create(Mount, Realm),
    Dispatch(Realm, NodeId, &'static CStr),
    Retain(Realm, NodeId, Ticket),
    Release(Realm, NodeId, Ticket),
    Script(Realm, NodeId, String, String),
    Interactive(Realm),
    Pump(Realm),
    Load(Realm),
    Finish(Realm),
}
#[derive(Default)]
pub(super) struct Run {
    todo: Vec<Operation>,
    source: Option<(String, String)>,
}
impl Run {
    pub fn push(&mut self, op: Operation) {
        self.todo.push(op);
    }
}
#[repr(u32)]
#[derive(Default)]
enum Action {
    #[default]
    Done,
    Create,
    Drop,
    Script,
    Lifecycle,
    Dispatch,
    Links,
    Retain,
    Release,
}
#[repr(C)]
#[derive(Default)]
struct Step {
    kind: Action,
    realm: Realm,
    target: u64,
    data: *const u8,
    len: usize,
    url: *const u8,
    size: usize,
    result: Output,
}
const _: () = assert!(size_of::<Step>() == 112);
impl Step {
    fn new(kind: Action, realm: Realm) -> Self {
        Self {
            kind,
            realm,
            ..Default::default()
        }
    }
    fn event(realm: Realm, name: &CStr, flags: u64) -> Self {
        Self {
            data: name.as_ptr().cast(),
            target: flags,
            ..Self::new(Action::Lifecycle, realm)
        }
    }
}
impl Session {
    fn pump(&mut self, realm: Realm, run: &mut Run) -> Option<Step> {
        let services = &mut self.services;
        let waiting = services.loading.waiting(realm);
        let doc = services.loading.documents.get_mut(&realm)?;
        if let Some((frame, id, result)) = doc.commits.pop_front() {
            if let Some(child) = services
                .loading
                .frames
                .get_mut(&frame)
                .filter(|c| c.ticket == Some(id))
            {
                child.ticket = None;
                if let Some(snapshot) = result {
                    run.push(Operation::Create(
                        Mount {
                            parent: realm,
                            node: frame,
                            snapshot,
                        },
                        child.active,
                    ));
                } else {
                    child.waiting = false;
                    run.push(Operation::Dispatch(realm, frame, c"load"));
                }
            }
            return None;
        }
        if doc
            .stylesheets
            .next(&mut services.tree, doc.node, realm, run)
            || doc.scripts.next(
                realm,
                doc.phase == Phase::Deferred,
                !doc.stylesheets.blocking(),
                run,
            )
            || !doc.advanceable(waiting)
        {
            return None;
        }
        match doc.phase {
            Phase::Parsing => {
                let next = services.tree.parse_step(doc.parser.as_mut()?);
                let mut step = Step::new(Action::Links, realm);
                if let Some(node) = next {
                    let change = match services.tree[node].name.as_str() {
                        "iframe" => ResourceChange::Frame(node),
                        "link" => ResourceChange::Link(node),
                        _ => ResourceChange::Script(node),
                    };
                    run.push(Operation::Pump(realm));
                    run.push(Operation::Discover(change, true));
                } else {
                    doc.parser = None;
                    doc.phase = Phase::Deferred;
                    run.push(Operation::Interactive(realm));
                }
                services.graph.links.clear();
                self.finish_links(&mut step.result)?;
                (step.result.link_count != 0).then_some(step)
            }
            Phase::Deferred => {
                doc.phase = Phase::Children;
                Some(Step::event(realm, c"DOMContentLoaded", 2))
            }
            Phase::Children => {
                services.tree.ready(doc.node, 2)?;
                doc.phase = Phase::Idle;
                run.push(Operation::Load(realm));
                Some(Step::event(realm, c"readystatechange", 0))
            }
            Phase::Idle => None,
        }
    }
    fn target_step(&mut self, realm: Realm, node: NodeId, kind: Action) -> Option<Step> {
        self.services.graph.links.clear();
        let mut result = self.expose(node)?;
        self.export_links(&mut result);
        Some(Step {
            target: result.handle,
            result,
            ..Step::new(kind, realm)
        })
    }
    fn advance(&mut self, run: &mut Run) -> Option<Step> {
        use Operation::*;
        while let Some(op) = run.todo.pop() {
            let services = &mut self.services;
            let load = &mut services.loading;
            match op {
                Discover(ResourceChange::DetachLink(node), _) => services.detach_link(node),
                Discover(ResourceChange::Link(node), parser) => self.prepare_link(node, parser),
                Discover(ResourceChange::DetachFrame(node), _) => {
                    if let Some(old) = load.detach(node) {
                        return Some(Step::new(Action::Drop, old));
                    }
                }
                Discover(ResourceChange::Script(node), parser) => {
                    if services.tree.connected(node)
                        && let Some(owner) = load.owner(services.tree.document(node))
                    {
                        self.prepare_script(owner, node, parser, run);
                    }
                }
                Discover(ResourceChange::Frame(node), _) => {
                    if services.tree.connected(node)
                        && let Some(owner) = load.owner(services.tree.document(node))
                    {
                        self.prepare_frame(owner, node, run);
                    }
                }
                Navigate(realm, node, initial) => self.navigate_frame(realm, node, initial, run),
                Create(mount, old) => {
                    if load.documents.contains_key(&mount.parent)
                        && services.tree.connected(mount.node)
                    {
                        let parent = mount.parent;
                        load.mounting = Some(mount);
                        return Some(Step {
                            target: old.into(),
                            ..Step::new(Action::Create, parent)
                        });
                    }
                }
                Script(realm, node, url, source) => {
                    let Some(doc) = load.documents.get_mut(&realm) else {
                        continue;
                    };
                    if !services.tree.contains_id(node) || services.tree.document(node) != doc.node
                    {
                        continue;
                    }
                    doc.current.push(node);
                    services.tree.set_current_script(doc.node, Some(node));
                    let step = Step {
                        url: url.as_ptr(),
                        size: url.len(),
                        data: source.as_ptr(),
                        len: source.len(),
                        ..Step::new(Action::Script, realm)
                    };
                    run.source = Some((url, source));
                    return Some(step);
                }
                Dispatch(realm, node, name) => {
                    let Some(doc) = load.documents.get(&realm) else {
                        continue;
                    };
                    if !services.tree.contains_id(node) || services.tree.document(node) != doc.node
                    {
                        continue;
                    }
                    return Some(Step {
                        data: name.as_ptr().cast(),
                        ..self.target_step(realm, node, Action::Dispatch)?
                    });
                }
                Retain(realm, node, id) | Release(realm, node, id) => {
                    if !load.documents.contains_key(&realm) {
                        continue;
                    }
                    let action = if matches!(op, Retain(..)) {
                        Action::Retain
                    } else {
                        Action::Release
                    };
                    return Some(Step {
                        size: id as usize,
                        ..self.target_step(realm, node, action)?
                    });
                }
                Interactive(realm) => {
                    if let Some(doc) = load.documents.get(&realm) {
                        services.tree.ready(doc.node, 1)?;
                        return Some(Step::event(realm, c"readystatechange", 0));
                    }
                }
                Pump(realm) => {
                    if let Some(step) = self.pump(realm, run) {
                        return Some(step);
                    }
                }
                Load(realm) => {
                    if load.documents.contains_key(&realm) {
                        run.push(Finish(realm));
                        return Some(Step::event(realm, c"load", 1));
                    }
                }
                Finish(realm) => {
                    let Some(doc) = load.documents.get_mut(&realm) else {
                        continue;
                    };
                    if let Some((parent, node)) = doc.parent {
                        if let Some(frame) = load
                            .frames
                            .get_mut(&node)
                            .filter(|c| c.active == realm && c.ticket.is_none())
                        {
                            frame.waiting = false;
                            run.push(Dispatch(parent, node, c"load"));
                        }
                    } else {
                        doc.notify = true;
                    }
                }
            }
        }
        Some(Step::default())
    }
}
#[unsafe(no_mangle)]
extern "C" fn bindings_begin_load(s: &mut Session, origin: Realm, nested: bool) -> u64 {
    catch_unwind(AssertUnwindSafe(|| {
        let mut run = Run::default();
        if nested {
            run.todo.extend(
                s.services
                    .loading
                    .changes
                    .drain(..)
                    .rev()
                    .map(|change| Operation::Discover(change, false)),
            );
        } else {
            run.push(Operation::Pump(origin));
        }
        let id = s.allocate_id();
        s.services.loading.runs.insert(id, run);
        id
    }))
    .unwrap_or_default()
}
#[unsafe(no_mangle)]
extern "C" fn bindings_load_step(s: &mut Session, id: u64, out: *mut Step) -> bool {
    crate::reply(out, || {
        let mut run = s.services.loading.runs.remove(&id)?;
        let result = s.advance(&mut run);
        s.services.loading.runs.insert(id, run);
        result
    })
}
#[unsafe(no_mangle)]
extern "C" fn bindings_end_load(s: &mut Session, id: u64) {
    s.services.loading.runs.remove(&id);
    s.services.loading.mounting = None;
}
#[unsafe(no_mangle)]
extern "C" fn bindings_finish_script(s: &mut Session, realm: Realm) {
    if let Some(doc) = s.services.loading.documents.get_mut(&realm) {
        doc.current.pop();
        s.services
            .tree
            .set_current_script(doc.node, doc.current.last().copied());
    }
}
