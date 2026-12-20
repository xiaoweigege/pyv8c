use super::*;
impl Dom {
    pub fn connected(&self, id: u64) -> bool {
        let mut at = id;
        while let Some(node) = self.nodes.get(&at) {
            if node.kind == 9 {
                return true;
            }
            at = node.parent;
        }
        false
    }

    pub fn frame_changes(&self, root: u64) -> (u64, Vec<u64>) {
        let node = &self.nodes[&root];
        if node.name != "iframe" && node.children.is_empty() {
            return (0, Vec::new());
        }
        let mut frames = Vec::new();
        let mut pending = vec![root];
        while let Some(id) = pending.pop() {
            let current = &self.nodes[&id];
            if current.name == "iframe" {
                frames.push(id);
            }
            pending.extend(current.children.iter().rev());
        }
        let realm = self.nodes[&node.document].realm;
        if frames.is_empty()
            || self.active.get(&realm) != Some(&node.document)
            || !self.connected(root)
        {
            return (0, frames);
        }
        (realm, frames)
    }

    pub fn frame_position(
        &self,
        realm: u64,
        root: u64,
        attached: impl Fn(u64) -> bool,
    ) -> Option<usize> {
        let mut pending = vec![*self.active.get(&realm)?];
        let mut position = 0;
        while let Some(id) = pending.pop() {
            if id == root {
                return (self.nodes[&id].name == "iframe").then_some(position);
            }
            let current = &self.nodes[&id];
            position += usize::from(current.name == "iframe" && attached(id));
            pending.extend(current.children.iter().rev());
        }
        None
    }

    pub(super) fn within(&self, mut node: u64, ancestor: u64) -> bool {
        while node != 0 {
            if node == ancestor {
                return true;
            }
            node = self.nodes[&node].parent;
        }
        false
    }

    pub fn remove(&mut self, parent: u64, child: u64) -> Result<()> {
        self.node(parent)?;
        if self.node(child)?.parent != parent {
            return Err(NOT_FOUND);
        }
        let index = self.nodes[&child].index;
        let children = &mut self.nodes.get_mut(&parent).unwrap().children;

        let previous = index.checked_sub(1).map(|i| children[i]).unwrap_or(0);
        let next = children.get(index + 1).copied().unwrap_or(0);
        children.remove(index);
        let len = children.len();
        for i in index..len {
            let id = self.nodes[&parent].children[i];
            self.nodes.get_mut(&id).unwrap().index = i;
        }
        let n = self.nodes.get_mut(&child).unwrap();
        n.parent = 0;
        n.index = 0;
        self.notify(Mutation {
            kind: 1,
            nodes: [parent, 0, child, previous, next],
            name: vec![],
        });
        Ok(())
    }

    pub fn detach(&mut self, child: u64) -> Result<bool> {
        let parent = self.node(child)?.parent;
        if parent == 0 {
            return Ok(false);
        }
        self.remove(parent, child)?;
        Ok(true)
    }

    fn adopt_tree(&mut self, child: u64, document: u64) {
        if self.nodes[&child].document == document {
            return;
        }
        let mut pending = vec![child];
        while let Some(id) = pending.pop() {
            let node = self.nodes.get_mut(&id).unwrap();
            node.document = document;
            pending.extend(&node.children);
        }
    }

    pub fn adopt(&mut self, document: u64, child: u64) -> Result<()> {
        if self.node(document)?.kind != 9 || self.node(child)?.kind == 9 {
            return Err(UNSUPPORTED);
        }
        self.detach(child)?;
        self.adopt_tree(child, document);
        Ok(())
    }

    pub(super) fn link(nodes: &mut HashMap<u64, Node>, parent: u64, child: u64) {
        let children = &mut nodes.get_mut(&parent).unwrap().children;
        let index = children.len();
        children.push(child);
        let n = nodes.get_mut(&child).unwrap();
        n.parent = parent;
        n.index = index;
    }
    pub fn append(&mut self, parent: u64, child: u64) -> Result<()> {
        let p = self.node(parent)?;
        let document = p.document;
        if p.kind != 1 || !matches!(self.node(child)?.kind, 1 | 3 | 8) || self.within(parent, child)
        {
            return Err(HIERARCHY);
        }
        self.detach(child)?;
        self.adopt_tree(child, document);
        let previous = self.nodes[&parent].children.last().copied().unwrap_or(0);
        Self::link(&mut self.nodes, parent, child);
        self.notify(Mutation {
            kind: 1,
            nodes: [parent, child, 0, previous, 0],
            name: vec![],
        });
        Ok(())
    }
}
