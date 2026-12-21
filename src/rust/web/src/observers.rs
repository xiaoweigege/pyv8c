//! Observer registration and notification order. No callbacks or JS handles.
use crate::tree::{Mutation, MutationKind, NodeId};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub struct Options {
    pub attributes: bool,
    pub attribute_old_value: bool,
    pub filter: Option<Vec<String>>,
    pub character_data: bool,
    pub character_data_old_value: bool,
    pub child_list: bool,
    pub subtree: bool,
}

impl Options {
    pub fn valid(&self) -> bool {
        (self.child_list || self.attributes || self.character_data)
            && (self.attributes || !self.attribute_old_value && self.filter.is_none())
            && (self.character_data || !self.character_data_old_value)
    }

    fn matches(&self, kind: &MutationKind) -> Option<bool> {
        match kind {
            MutationKind::Attributes { name, .. }
                if self.attributes
                    && self
                        .filter
                        .as_ref()
                        .is_none_or(|names| names.contains(name)) =>
            {
                Some(self.attribute_old_value)
            }
            MutationKind::CharacterData { .. } if self.character_data => {
                Some(self.character_data_old_value)
            }
            MutationKind::ChildList { .. } if self.child_list => Some(false),
            _ => None,
        }
    }
}

struct Registration {
    options: Options,
    // Descendants removed since the last delivery still belong to this
    // registration. Re-observing one target only resets its own registrations.
    transient: HashSet<NodeId>,
}

struct Observer {
    realm: u32,
    targets: HashMap<NodeId, Registration>,
    records: Vec<u64>,
}

impl Observer {
    fn finish_batch(&mut self) -> Vec<u64> {
        for registration in self.targets.values_mut() {
            registration.transient.clear();
        }
        std::mem::take(&mut self.records)
    }
}

#[derive(Default)]
pub struct Observers {
    // The binding session allocates monotonically increasing object IDs.
    entries: BTreeMap<u64, Observer>,
    // Blink sorts the notification set by observer creation priority.
    pending: HashMap<u32, BTreeSet<u64>>,
    registrations: usize,
}

pub struct Delivery {
    pub observer: u64,
    /// None schedules cleanup of transient registrations without a record.
    pub record: Option<bool>,
    pub enqueue: bool,
}

pub struct Cleanup {
    pub observer: u64,
    pub targets: Vec<NodeId>,
    pub release_callback: bool,
}

impl Observers {
    pub fn register(&mut self, id: u64, realm: u32) {
        self.entries.insert(
            id,
            Observer {
                realm,
                targets: HashMap::new(),
                records: Vec::new(),
            },
        );
    }
    pub fn observe(&mut self, id: u64, target: NodeId, options: Options) -> Option<()> {
        if !options.valid() {
            return None;
        }
        let entry = self.entries.get_mut(&id)?;
        if entry
            .targets
            .insert(
                target,
                Registration {
                    options,
                    transient: HashSet::new(),
                },
            )
            .is_none()
        {
            self.registrations += 1;
        }
        Some(())
    }
    pub fn disconnect(&mut self, id: u64) -> Cleanup {
        let mut targets = Vec::new();
        if let Some(entry) = self.entries.get_mut(&id) {
            self.registrations -= entry.targets.len();
            entry.records = Vec::new();
            targets.extend(std::mem::take(&mut entry.targets).into_keys());
        }
        Cleanup {
            observer: id,
            targets,
            release_callback: false,
        }
    }
    pub fn release(&mut self, id: u64) {
        if let Some(observer) = self.entries.remove(&id) {
            self.registrations -= observer.targets.len();
            if let Some(batch) = self.pending.get_mut(&observer.realm) {
                batch.remove(&id);
            }
        }
    }
    pub fn collecting(&self) -> bool {
        self.registrations != 0
    }
    pub fn forget_target(&mut self, node: NodeId) {
        if self.collecting() {
            for observer in self.entries.values_mut() {
                self.registrations -= usize::from(observer.targets.remove(&node).is_some());
            }
        }
    }
    pub fn push_record(&mut self, id: u64, record: u64) -> Option<()> {
        self.entries.get_mut(&id)?.records.push(record);
        Some(())
    }
    // takeRecords does not end transient subtree observation. Only the
    // notification checkpoint (or cancellation of it) ends that interval.
    pub fn take_records(&mut self, id: u64) -> Vec<u64> {
        self.entries
            .get_mut(&id)
            .map(|observer| std::mem::take(&mut observer.records))
            .unwrap_or_default()
    }
    pub fn enqueue(&mut self, mutation: &Mutation) -> Vec<Delivery> {
        let mut deliveries = Vec::new();
        for (&id, observer) in &mut self.entries {
            let mut record = None;
            let mut transient = false;
            for (&node, registration) in &mut observer.targets {
                let options = &registration.options;
                if node != mutation.target
                    && !(options.subtree
                        && (mutation.ancestors.contains(&node)
                            || registration.transient.contains(&mutation.target)
                            || mutation
                                .ancestors
                                .iter()
                                .any(|n| registration.transient.contains(n))))
                {
                    continue;
                }
                if let Some(old) = options.matches(&mutation.kind) {
                    record = Some(record.unwrap_or(false) || old);
                }
                if options.subtree
                    && let MutationKind::ChildList { removed, .. } = &mutation.kind
                    && !removed.is_empty()
                {
                    registration.transient.extend(removed);
                    transient = true;
                }
            }
            if transient || record.is_some() {
                let batch = self.pending.entry(observer.realm).or_default();
                let enqueue = batch.is_empty();
                batch.insert(id);
                deliveries.push(Delivery {
                    observer: id,
                    record,
                    enqueue,
                });
            }
        }
        deliveries
    }
    // Clone the notification set once but drain each observer only as its
    // turn arrives. Earlier callbacks can mutate or disconnect later ones.
    pub fn begin(&mut self, realm: u32) -> Vec<u64> {
        self.pending
            .remove(&realm)
            .unwrap_or_default()
            .into_iter()
            .collect()
    }
    pub fn deliver(&mut self, id: u64) -> Vec<u64> {
        self.entries
            .get_mut(&id)
            .map(Observer::finish_batch)
            .unwrap_or_default()
    }

    // Include a partially delivered batch: begin() already removed it from
    // pending before the interrupted JS listener ran.
    pub fn reset(&mut self, realm: u32, retiring: bool) -> Vec<Cleanup> {
        self.pending.remove(&realm);
        let mut cleanup = Vec::new();
        self.entries.retain(|&id, observer| {
            if observer.realm != realm {
                return true;
            }
            let targets = if retiring {
                self.registrations -= observer.targets.len();
                std::mem::take(&mut observer.targets).into_keys().collect()
            } else {
                observer.finish_batch();
                Vec::new()
            };
            cleanup.push(Cleanup {
                observer: id,
                targets,
                release_callback: retiring,
            });
            !retiring
        });
        cleanup
    }
}
