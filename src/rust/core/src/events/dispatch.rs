use super::{CallbackId, Kind, Target};
use crate::dom::Dom;
use std::collections::VecDeque;

struct Visit {
    current: Target,
    phase: u32,
    capture: bool,
}
pub(crate) struct Invocation {
    pub id: CallbackId,
    pub target: Target,
    pub current: Target,
    pub phase: u32,
    pub bubbles: bool,
    pub once: bool,
    pub handler: bool,
}
// Local to the synchronous dispatch call, so nested dispatch has its own cursor.
pub(crate) struct Dispatch {
    realm: u64,
    document: u64,
    kind: Kind,
    bubbles: bool,
    target: Target,
    visits: VecDeque<Visit>,
    snapshot: VecDeque<CallbackId>,
}
impl Dispatch {
    pub fn new(dom: &Dom, realm: u64, node: u64, kind: Kind) -> Option<Self> {
        let document = dom.active_document(realm)?;
        let current = match (node, &kind) {
            (0, Kind::Load) => Target::Window(realm),
            (0, Kind::Custom(name))
                if matches!(name.as_ref(), "unhandledrejection" | "rejectionhandled") =>
            {
                Target::Window(realm)
            }
            (0, _) => Target::Node(document),
            _ => Target::Node(node),
        };
        let bubbles = kind == Kind::Parsed;
        Self::start(dom, realm, current, kind, bubbles, true)
    }
    pub fn start(
        dom: &Dom,
        realm: u64,
        current: Target,
        kind: Kind,
        bubbles: bool,
        trusted: bool,
    ) -> Option<Self> {
        let document = dom.active_document(realm)?;
        let window = Target::Window(realm);
        // Window load uses the legacy target override (Document) and no ancestors.
        let target = if trusted && current == window && kind == Kind::Load {
            Target::Node(document)
        } else {
            current
        };
        let mut ancestors = Vec::new();
        if let Target::Node(mut at) = current {
            while let Ok(n) = dom.node(at) {
                if n.parent == 0 {
                    if at == document && kind != Kind::Load {
                        ancestors.push(window);
                    }
                    break;
                }
                at = n.parent;
                ancestors.push(Target::Node(at));
            }
        }
        let mut visits = VecDeque::new();
        for &current in ancestors.iter().rev() {
            visits.push_back(Visit {
                current,
                phase: 1,
                capture: true,
            });
        }

        for capture in [true, false] {
            visits.push_back(Visit {
                current,
                phase: 2,
                capture,
            });
        }
        if bubbles {
            for current in ancestors {
                visits.push_back(Visit {
                    current,
                    phase: 3,
                    capture: false,
                });
            }
        }
        let mut dispatch = Self {
            realm,
            document,
            kind,
            bubbles,
            target,
            visits,
            snapshot: VecDeque::new(),
        };
        dispatch.enter(dom);
        Some(dispatch)
    }
    // Snapshot each invocation separately. Removal is live, additions may run
    // in a later phase, and replacement of a handler keeps its original slot.
    fn enter(&mut self, dom: &Dom) {
        if let Some(v) = self.visits.front()
            && let Some(list) = dom.events.lists.get(&(v.current, self.kind.clone()))
        {
            self.snapshot.extend(
                list.iter()
                    .filter_map(|(&id, l)| (l.key.capture() == v.capture).then_some(id)),
            );
        }
    }
    pub fn next(&mut self, dom: &mut Dom) -> Option<Invocation> {
        if dom.active_document(self.realm) != Some(self.document) {
            return None;
        }
        while let Some(visit) = self.visits.front() {
            let current = visit.current;
            while let Some(id) = self.snapshot.pop_front() {
                let Some(listener) = dom
                    .events
                    .lists
                    .get(&(current, self.kind.clone()))
                    .and_then(|list| list.get(&id))
                else {
                    continue;
                };
                let once = listener.once;
                let handler = listener.key == super::Key::Handler;
                if once {
                    dom.events.unlink(current, self.kind.clone(), id);
                }
                return Some(Invocation {
                    id,
                    once,
                    handler,
                    target: self.target,
                    current,
                    phase: visit.phase,
                    bubbles: self.bubbles,
                });
            }
            self.visits.pop_front();
            self.enter(dom);
        }
        None
    }
}

pub(crate) enum DispatchMode {
    Notify(u64),
    Signal(Target),
    Script(Target),
}
impl DispatchMode {
    pub fn trusted(&self) -> bool {
        !matches!(self, Self::Script(_))
    }
    pub fn start(self, dom: &Dom, realm: u64, kind: Kind, bubbles: bool) -> Option<Dispatch> {
        match self {
            Self::Notify(node) => Dispatch::new(dom, realm, node, kind),
            Self::Signal(target) | Self::Script(target) => {
                Dispatch::start(dom, realm, target, kind, bubbles, false)
            }
        }
    }
}
