//! Node identity is local to a bindings session, not a document or a JS wrapper.
//! Adoption changes document membership without renumbering an existing subtree.
use super::{HTML, MutationKind, Tree};
use std::ops::{Index, IndexMut};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId {
    slot: u32,
    generation: u32,
}
impl NodeId {
    const UNASSIGNED: Self = Self {
        slot: u32::MAX,
        generation: 0,
    };
}

#[derive(Clone, Default)]
pub struct FormState {
    pub checked: Option<bool>,
    pub checked_dirty: bool,
    pub selected_dirty: bool,
    pub selected: Option<bool>,
    pub indeterminate: bool,
    pub value: Option<String>,
}

#[derive(Clone)]
pub struct LiveNode {
    pub document: NodeId,
    pub kind: u16,
    pub name: String,
    pub namespace: String,
    pub prefix: Option<String>,
    pub text: String,
    pub attrs: Vec<(String, String)>,
    pub parent: Option<NodeId>,
    pub position: usize,
    pub children: Vec<NodeId>,
    pub form: Option<Box<FormState>>,
    pub(super) inline: super::style::InlineStyle,
    pub(super) force_async: bool,
    pub(super) started: bool,
}

impl LiveNode {
    pub fn new(document: NodeId, kind: u16, name: &str, text: &str) -> Self {
        Self {
            document,
            kind,
            name: name.into(),
            text: text.into(),
            namespace: if kind == 1 {
                HTML.into()
            } else {
                String::new()
            },
            parent: None,
            position: 0,
            children: vec![],
            attrs: vec![],
            prefix: None,
            form: None,
            inline: Default::default(),
            force_async: true,
            started: false,
        }
    }
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, v)| v.as_str())
    }
    pub fn qualified(&self) -> String {
        match &self.prefix {
            Some(prefix) => format!("{prefix}:{}", self.name),
            None => self.name.clone(),
        }
    }
}

#[derive(Default)]
pub(super) struct Document {
    pub style: super::style::State,
    pub base_uri: std::cell::RefCell<Option<(u64, String)>>,
    pub base_version: u64,
    pub current_script: Option<NodeId>,
    pub fallback_base: Option<String>,
    pub ready: usize,
    pub url: String,
}

struct Slot {
    generation: u32,
    node: Option<LiveNode>,
}
#[derive(Default)]
pub(super) struct Arena {
    slots: Vec<Slot>,
    free: Vec<u32>,
}
impl Arena {
    pub(super) fn allocate(&mut self, node: LiveNode) -> NodeId {
        if let Some(index) = self.free.pop() {
            let slot = &mut self.slots[index as usize];
            slot.node = Some(node);
            NodeId {
                slot: index,
                generation: slot.generation,
            }
        } else {
            let id = NodeId {
                slot: self.slots.len().try_into().expect("node storage exhausted"),
                generation: 1,
            };
            self.slots.push(Slot {
                node: Some(node),
                generation: 1,
            });
            id
        }
    }
    fn free(&mut self, id: NodeId) {
        let slot = &mut self.slots[id.slot as usize];
        debug_assert_eq!(id.generation, slot.generation);
        slot.node = None;
        if let Some(next) = slot.generation.checked_add(1) {
            slot.generation = next;
            self.free.push(id.slot);
        }
    }
}

impl Index<NodeId> for Tree {
    type Output = LiveNode;
    fn index(&self, id: NodeId) -> &LiveNode {
        let slot = &self.arena.slots[id.slot as usize];
        assert_eq!(id.generation, slot.generation);
        slot.node.as_ref().expect("released node")
    }
}
impl IndexMut<NodeId> for Tree {
    fn index_mut(&mut self, id: NodeId) -> &mut LiveNode {
        let slot = &mut self.arena.slots[id.slot as usize];
        assert_eq!(id.generation, slot.generation);
        slot.node.as_mut().expect("released node")
    }
}

impl Tree {
    pub fn contains_id(&self, id: NodeId) -> bool {
        self.arena
            .slots
            .get(id.slot as usize)
            .is_some_and(|s| s.generation == id.generation && s.node.is_some())
    }
    pub fn document_url(&self, id: NodeId) -> Option<&str> {
        Some(&self.documents.get(&id)?.url)
    }
    pub fn ready(&mut self, document: NodeId, value: usize) -> Option<()> {
        let state = self.documents.get_mut(&document)?;
        if value > 2 || value < state.ready {
            return None;
        }
        state.ready = value;
        Some(())
    }
    pub(super) fn new_document(&mut self, state: Document) -> NodeId {
        let id = self.allocate(LiveNode::new(NodeId::UNASSIGNED, 9, "#document", ""));
        self[id].document = id;
        self.documents.insert(id, state);
        id
    }
    pub(super) fn allocate(&mut self, node: LiveNode) -> NodeId {
        let id = self.arena.allocate(node);
        self.pending.push(id);
        id
    }
    pub(super) fn clone_shallow(&mut self, id: NodeId, document: NodeId) -> NodeId {
        let n = &self[id];
        if n.kind == 9 {
            // A cloned document has no browsing context or cookie access.
            return self.new_document(Document {
                url: self.documents[&id].url.clone(),
                ready: 2,
                ..Default::default()
            });
        }
        self.allocate(LiveNode {
            kind: n.kind,
            document,
            name: n.name.clone(),
            namespace: n.namespace.clone(),
            prefix: n.prefix.clone(),
            attrs: n.attrs.clone(),
            text: n.text.clone(),
            form: n.form.clone(),
            inline: n.inline.clone(),
            // A clone is not parser-inserted, but inherits already-started.
            force_async: n.attr("async").is_none(),
            started: n.started,
            parent: None,
            position: 0,
            children: Vec::new(),
        })
    }
    pub fn document(&self, id: NodeId) -> NodeId {
        self[id].document
    }
    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self[id].parent
    }
    pub fn root(&self, mut id: NodeId) -> NodeId {
        while let Some(parent) = self[id].parent {
            id = parent;
        }
        id
    }
    pub fn subtree(&self, root: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let mut pending = vec![root];
        std::iter::from_fn(move || {
            let id = pending.pop()?;
            pending.extend(self[id].children.iter().rev());
            Some(id)
        })
    }
    pub fn is_root(&self, id: NodeId) -> bool {
        self.contains_id(id) && self[id].parent.is_none()
    }
    pub fn release_root(&mut self, id: NodeId) {
        if !self.is_root(id) {
            return;
        }
        let mut pending = vec![id];
        while let Some(id) = pending.pop() {
            pending.append(&mut self[id].children);
            self.documents.remove(&id);
            if let Some(surface) = self.canvases.remove(&id) {
                self.canvas_bytes -= surface.capacity();
            }
            self.arena.free(id);
        }
    }
    pub fn take_changes(&mut self) -> (Vec<NodeId>, Vec<NodeId>) {
        (
            std::mem::take(&mut self.pending),
            std::mem::take(&mut self.moved),
        )
    }
    pub(super) fn changed(
        &mut self,
        parent: NodeId,
        removed: &[NodeId],
        added: &[NodeId],
        previous: Option<NodeId>,
        next: Option<NodeId>,
    ) {
        let base_changed = removed.iter().chain(added).any(|&root| {
            self.subtree(root)
                .any(|id| self[id].name == "base" && self[id].namespace == HTML)
        });
        if base_changed {
            self.invalidate_base_uri(self[parent].document);
        }
        self.structure = self.structure.wrapping_add(1);
        self.invalidate_sheet(parent);
        self.detach_sheets(parent, removed);
        if !removed.is_empty() {
            self.form_removed(parent);
        }
        self.moved.extend_from_slice(removed);
        self.moved.extend_from_slice(added);
        self.form_inserted(added);
        self.resource_children_changed(parent, removed, added);
        if self.collecting {
            self.record(
                parent,
                MutationKind::ChildList {
                    added: added.to_vec(),
                    removed: removed.to_vec(),
                    previous,
                    next,
                },
            );
        }
    }
    pub(super) fn adopted(&mut self, id: NodeId) {
        self.invalidate_style(id);
        self.moved.push(id);
        self.structure = self.structure.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_reused_slot_cannot_be_released_by_an_obsolete_id() {
        let mut tree = Tree::default();
        let new = || LiveNode::new(NodeId::UNASSIGNED, 3, "#text", "x");
        let old = tree.allocate(new());
        tree.release_root(old);
        let live = tree.allocate(new());
        assert_eq!(live.slot, old.slot);
        assert_ne!(live, old);
        tree.release_root(old);
        assert!(!tree.contains_id(old) && tree.contains_id(live));
    }
}
