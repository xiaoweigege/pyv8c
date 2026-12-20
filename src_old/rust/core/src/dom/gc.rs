use super::*;
impl Dom {
    pub fn retain(&mut self, id: u64) -> Result<()> {
        self.nodes.get_mut(&id).ok_or(5)?.pins += 1;
        Ok(())
    }

    pub fn release(&mut self, id: u64) -> Result<()> {
        let node = self.nodes.get_mut(&id).ok_or(5)?;
        if node.pins == 0 {
            return Err(ErrorCode::UnknownObject as i32);
        }
        node.pins -= 1;
        // A temporary mutation record pin often overlaps a live V8 wrapper.
        // Only removing the last pin can change the set of reachable nodes.
        if node.pins == 0 && !self.rooted(id) {
            self.sweep();
        }
        Ok(())
    }

    // Another pin on the path, or an active document, already keeps this
    // subtree alive. Detached nodes and retired documents take the full path.
    fn rooted(&self, mut id: u64) -> bool {
        while let Some(n) = self.nodes.get(&id) {
            if n.pins != 0 || self.active.get(&n.realm) == Some(&id) {
                return true;
            }
            id = n.parent;
        }
        false
    }
    pub fn sweep(&mut self) {
        let mut work: Vec<u64> = self.active.values().copied().collect();
        work.extend(
            self.nodes
                .iter()
                .filter(|(_, n)| n.pins > 0)
                .map(|(id, _)| *id),
        );
        work.extend(self.current_scripts.iter().map(|&(_, id)| id));
        for edges in self.parsers.values() {
            for &(parent, child) in edges {
                work.extend([parent, child]);
            }
        }
        for observer in self.observers.values() {
            for record in &observer.pending {
                work.extend(record.nodes);
            }
        }
        let mut marked = HashSet::new();
        while let Some(id) = work.pop() {
            if id == 0 || !marked.insert(id) {
                continue;
            }
            if let Some(node) = self.nodes.get(&id) {
                work.extend(&node.children);
                work.push(node.parent);
                work.push(node.document);
            }
        }
        let before = self.nodes.len();
        self.nodes.retain(|id, _| marked.contains(id));
        self.objects.sweep(&self.nodes);
        for observer in self.observers.values_mut() {
            observer.targets.retain(|id, _| self.nodes.contains_key(id));
        }
        self.events.sweep(&self.nodes);
        self.urls.retain(|id, _| self.nodes.contains_key(id));
        self.reclaimed += (before - self.nodes.len()) as u64;
    }

    pub fn clear(&mut self) {
        self.events = Default::default();
        self.active.clear();
        self.urls.clear();
        self.parsers.clear();
        self.current_scripts.clear();
        self.observers.clear();
        self.queued_agents.clear();
        self.reclaimed += self.nodes.len() as u64;
        self.nodes.clear();
        self.objects = Default::default();
    }

    pub fn close_realm(&mut self, realm: u64) {
        self.events.close(realm, &self.nodes);
        if let Some(doc) = self.active.remove(&realm) {
            self.parsers.remove(&doc);
        }
        self.sweep();
    }

    pub fn stats(&self) -> [u64; 3] {
        [self.created, self.reclaimed, self.nodes.len() as u64]
    }
}
