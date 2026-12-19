use super::{Dom, Result, UNSUPPORTED};

impl super::Node {
    pub fn script_started(&self) -> bool {
        self.script_started
    }
}
impl Dom {
    pub fn mark_script_started(&mut self, id: u64) -> Result<()> {
        let node = self.nodes.get_mut(&id).ok_or(5)?;
        if node.name != "script" {
            return Err(UNSUPPORTED);
        }
        node.script_started = true;
        Ok(())
    }

    pub fn push_current_script(&mut self, id: u64) -> Result<()> {
        let document = self.node(id)?.document;
        self.current_scripts.push((document, id));
        Ok(())
    }
    pub fn pop_current_script(&mut self) {
        self.current_scripts.pop();
    }

    pub fn script_async(&self, id: u64) -> Result<bool> {
        let element = self.node(id)?;
        Ok(element.force_async || element.attrs.contains_key("async"))
    }
    pub fn set_script_async(&mut self, id: u64, value: bool) -> Result<()> {
        self.nodes.get_mut(&id).ok_or(5)?.force_async = false;
        self.set_attr(
            id,
            &"async".encode_utf16().collect::<Vec<_>>(),
            value.then_some(&[][..]),
        )
        .map(|_| ())
    }
    pub fn current_script(&self, document: u64) -> u64 {
        self.current_scripts
            .iter()
            .rev()
            .find(|(doc, _)| *doc == document)
            .map_or(0, |&(_, id)| id)
    }
    pub fn script_candidates(&self, root: u64, subtree: bool) -> Vec<u64> {
        let n = &self.nodes[&root];
        if (n.name != "script" && (!subtree || n.children.is_empty())) || !self.connected(root) {
            return vec![];
        }
        let mut ids = Vec::new();
        let mut work = vec![root];
        while let Some(id) = work.pop() {
            let node = &self.nodes[&id];
            if node.name == "script" && !node.script_started {
                ids.push(id);
            }
            if subtree {
                work.extend(node.children.iter().rev());
            }
        }
        ids
    }
    pub fn set_script_text(&mut self, id: u64, text: &[u16]) -> Result<()> {
        if self.node(id)?.name != "script" {
            return Err(UNSUPPORTED);
        }
        let doc = self.nodes[&id].document;
        for child in self.nodes[&id].children.clone() {
            self.remove(id, child)?;
        }
        if !text.is_empty() {
            let child = self.allocate(3, self.nodes[&doc].realm, doc, "#text");
            let node = self.nodes.get_mut(&child).unwrap();
            node.text.extend_from_slice(text);
            Self::link(&mut self.nodes, id, child);
            self.notify(super::Mutation {
                kind: 1,
                nodes: [id, child, 0, 0, 0],
                name: vec![],
            });
        }
        self.sweep();
        Ok(())
    }
}
