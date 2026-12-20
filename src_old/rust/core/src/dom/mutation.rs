use super::*;
impl Dom {
    pub(super) fn notify(&mut self, record: Mutation) {
        let mut interested = Vec::new();
        for (&id, observer) in &self.observers {
            if observer.targets.iter().any(|(&target, options)| {
                let flags = options.flags;
                (target == record.nodes[0]
                    || flags & 4 != 0 && self.within(record.nodes[0], target))
                    && (record.kind == 1 && flags & 1 != 0
                        || record.kind == 2
                            && flags & 2 != 0
                            && options
                                .filter
                                .as_ref()
                                .is_none_or(|names| names.contains(&record.name)))
            }) {
                interested.push(id);
            }
        }
        for id in interested {
            self.observers
                .get_mut(&id)
                .unwrap()
                .pending
                .push_back(record.clone());
        }
    }

    pub fn observe(
        &mut self,
        observer: u64,
        target: u64,
        mut options: Observation,
        owner_realm: u64,
        callback_realm: u64,
        agent: u64,
    ) -> Result<()> {
        if observer == 0
            || agent == 0
            || self.active_document(owner_realm).is_none()
            || self.active_document(callback_realm).is_none()
        {
            return Err(ErrorCode::StaleDocument as i32);
        }
        self.node(target)?;
        if options.filter.is_some() {
            if options.flags & 16 != 0 && options.flags & 2 == 0 {
                return Err(ErrorCode::InvalidArgument as i32);
            }
            options.flags |= 2;
        }
        if options.flags & 8 != 0 {
            return Err(UNSUPPORTED);
        }
        if options.flags & 3 == 0 {
            return Err(ErrorCode::InvalidArgument as i32);
        }
        let entry = self.observers.entry(observer).or_default();
        if entry.agent != 0 && (entry.agent != agent || entry.callback_realm != callback_realm) {
            return Err(ErrorCode::InvalidArgument as i32);
        }
        if entry.agent == 0 {
            entry.owner_realm = owner_realm;
        }
        entry.agent = agent;
        entry.callback_realm = callback_realm;
        entry.targets.insert(target, options);
        Ok(())
    }

    // A cross-Realm observer cannot outlive either its object or its callback.
    pub fn retire_observers(&mut self, realm: u64) -> Vec<u64> {
        let mut retired = Vec::new();
        let mut sweep = false;
        self.observers.retain(|&id, o| {
            if o.owner_realm != realm && o.callback_realm != realm {
                return true;
            }
            retired.push(id);
            sweep |= !o.pending.is_empty();
            false
        });
        if sweep {
            self.sweep();
        }
        retired
    }

    pub fn disconnect(&mut self, observer: u64) {
        if self
            .observers
            .remove(&observer)
            .is_some_and(|o| !o.pending.is_empty())
        {
            self.sweep();
        }
    }

    pub fn pop(&mut self, observer: u64) -> Option<Mutation> {
        let record = self.observers.get_mut(&observer)?.pending.pop_front()?;
        // Keep all record references alive until the C++ reply is released.
        for id in record.nodes.into_iter().filter(|id| *id != 0) {
            self.retain(id).unwrap();
        }
        Some(record)
    }
}

impl Dom {
    pub fn retry_observers(&mut self, agent: u64) {
        self.queued_agents.remove(&agent);
    }
    // Only matching mutations enqueue a notification. BTreeMap order is creation order.
    pub fn schedule_observers(&mut self) -> Vec<u64> {
        let mut realms = Vec::new();
        for o in self.observers.values() {
            if !o.pending.is_empty() && o.agent != 0 && self.queued_agents.insert(o.agent) {
                realms.extend([o.callback_realm, o.agent]);
            }
        }
        realms
    }
    pub fn deliver_observers(&mut self, agent: u64) -> Vec<u64> {
        if !self.queued_agents.remove(&agent) {
            return Vec::new();
        }
        self.observers
            .iter()
            .filter_map(|(&id, o)| (o.agent == agent && !o.pending.is_empty()).then_some(id))
            .collect()
    }
}
