//! Shared per-browser state. Page runtimes retain only a profile lease.
use crate::{
    error::ErrorCode,
    resources::http::{Executor, HttpSession},
};
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

pub(crate) trait Endpoint: Send + Sync {
    fn key(&self) -> usize;
    fn signal(&self) -> i32;
    fn join(&self) -> i32;
}
type Lease = Arc<dyn Endpoint>;
fn stop(groups: &[Lease]) -> i32 {
    let mut first = 0;
    for group in groups {
        let status = group.signal();
        if first == 0 {
            first = status;
        }
    }
    for group in groups {
        let status = group.join();
        if first == 0 {
            first = status;
        }
    }
    first
}
struct Profile {
    groups: HashMap<usize, Lease>,
    session: Arc<HttpSession>,
    pending: usize,
    closing: bool,
    diagnostics: Arc<Mutex<BTreeMap<i32, u64>>>,
}
#[derive(Default)]
enum Phase {
    #[default]
    Open,
    Closing,
    Closed(i32),
}
#[derive(Default)]
pub(crate) struct Browser {
    executor: Option<Arc<Executor>>,
    phase: Phase,
    last: u64,
    profiles: HashMap<u64, Profile>,
}
impl Browser {
    pub fn executor(&mut self) -> Result<Arc<Executor>, ErrorCode> {
        if !matches!(self.phase, Phase::Open) {
            return Err(ErrorCode::Closed);
        }
        Ok(self.executor.get_or_insert_with(Arc::default).clone())
    }
    pub fn register(&mut self, session: HttpSession) -> Result<u64, ErrorCode> {
        if !matches!(self.phase, Phase::Open) {
            return Err(ErrorCode::Closed);
        }
        self.last = self.last.checked_add(1).ok_or(ErrorCode::Overflow)?;
        self.profiles.insert(
            self.last,
            Profile {
                session: Arc::new(session),
                groups: HashMap::new(),
                pending: 0,
                closing: false,
                diagnostics: Arc::default(),
            },
        );
        Ok(self.last)
    }
    pub fn remove(&mut self, id: u64) {
        self.profiles.remove(&id);
    }
    pub fn diagnostics(&self, id: u64) -> Option<Arc<Mutex<BTreeMap<i32, u64>>>> {
        self.profiles
            .get(&id)
            .map(|profile| profile.diagnostics.clone())
    }
    pub fn finish(&mut self, status: i32) {
        if !matches!(self.phase, Phase::Closed(_)) {
            self.phase = Phase::Closed(status);
            self.profiles.clear();
            self.executor.take();
        }
    }
}
use std::sync::{Condvar, Mutex, MutexGuard};
#[derive(Default)]
pub(crate) struct Directory {
    state: Mutex<Browser>,
    changed: Condvar,
}
impl Directory {
    pub fn lock(&self) -> MutexGuard<'_, Browser> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn wait<'a>(&self, s: MutexGuard<'a, Browser>) -> MutexGuard<'a, Browser> {
        self.changed.wait(s).unwrap_or_else(|e| e.into_inner())
    }
    pub fn remove(&self, id: u64) {
        self.lock().remove(id);
        self.changed.notify_all();
    }
    pub fn finish(&self, status: i32) {
        self.lock().finish(status);
        self.changed.notify_all();
    }
    pub fn create_group(
        &self,
        id: u64,
        open: impl FnOnce(&Arc<HttpSession>) -> Result<Lease, i32>,
    ) -> Result<(), i32> {
        struct Reservation<'a>(&'a Directory, u64);
        impl Drop for Reservation<'_> {
            fn drop(&mut self) {
                self.0.release(self.1);
            }
        }
        let session = self.reserve(id).map_err(|e| e as i32)?;
        let _reservation = Reservation(self, id);
        // The adapter may synchronously enter an owner thread. Never hold the directory lock here.
        let endpoint = open(&session)?;
        if let Err(error) = self.publish(id, endpoint.clone()) {
            let status = stop(&[endpoint]);
            return Err(if status == 0 { error as i32 } else { status });
        }
        Ok(())
    }
    fn reserve(&self, id: u64) -> Result<Arc<HttpSession>, ErrorCode> {
        let mut s = self.lock();
        if !matches!(s.phase, Phase::Open) {
            return Err(ErrorCode::Closed);
        }
        let p = s
            .profiles
            .get_mut(&id)
            .filter(|p| !p.closing)
            .ok_or(ErrorCode::Closed)?;
        p.pending = p.pending.checked_add(1).ok_or(ErrorCode::Overflow)?;
        Ok(p.session.clone())
    }
    fn release(&self, id: u64) {
        let mut s = self.lock();
        if let Some(p) = s.profiles.get_mut(&id) {
            p.pending -= 1;
            if p.pending == 0 {
                self.changed.notify_all();
            }
        }
    }
    fn publish(&self, id: u64, lease: Lease) -> Result<(), ErrorCode> {
        let mut s = self.lock();
        if !matches!(s.phase, Phase::Open) {
            return Err(ErrorCode::Closed);
        }
        let p = s
            .profiles
            .get_mut(&id)
            .filter(|p| !p.closing && p.pending != 0)
            .ok_or(ErrorCode::Closed)?;
        match p.groups.entry(lease.key()) {
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(lease);
                Ok(())
            }
            _ => Err(ErrorCode::AlreadySettled),
        }
    }
    pub fn close_page(&self, id: u64, key: usize) -> i32 {
        let lease = self
            .lock()
            .profiles
            .get(&id)
            .and_then(|p| p.groups.get(&key))
            .cloned();
        let Some(lease) = lease else {
            return 0;
        };
        // Keep visible until join finishes so concurrent cascade cannot miss it.
        let status = stop(std::slice::from_ref(&lease));
        if let Some(p) = self.lock().profiles.get_mut(&id) {
            p.groups.remove(&key);
        }
        status
    }
    // Claim teardown before detaching any adapter resources. Only the winner
    // finalizes diagnostics/platform and publishes completion to other closers.
    pub fn seal(&self, id: u64) -> Result<i32, ErrorCode> {
        let mut s = self.lock();
        let groups: Vec<Lease> = loop {
            match s.phase {
                Phase::Closed(_) => return Err(ErrorCode::AlreadySettled),
                Phase::Closing => {
                    s = self.wait(s);
                    continue;
                }
                Phase::Open => {}
            }
            if id == 0 {
                s.phase = Phase::Closing;
                break s
                    .profiles
                    .values()
                    .flat_map(|p| p.groups.values().cloned())
                    .collect();
            }
            let p = s.profiles.get_mut(&id).ok_or(ErrorCode::AlreadySettled)?;
            if p.closing {
                s = self.wait(s);
                continue;
            }
            p.closing = true;
            break p.groups.values().cloned().collect();
        };
        drop(s);
        let status = stop(&groups);
        let mut s = self.lock();
        while s.profiles.iter().any(|(&key, p)| {
            if id == 0 {
                p.pending != 0 || p.closing
            } else {
                key == id && p.pending != 0
            }
        }) {
            s = self.wait(s);
        }
        for (&key, p) in &mut s.profiles {
            if id == 0 || key == id {
                p.groups.clear();
            }
        }
        drop(s);
        drop(groups);
        Ok(status)
    }
    pub fn closed_status(&self) -> i32 {
        match self.lock().phase {
            Phase::Closed(status) => status,
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    struct Probe(mpsc::Sender<bool>);
    impl Endpoint for Probe {
        fn key(&self) -> usize {
            1
        }
        fn signal(&self) -> i32 {
            self.0.send(false).unwrap();
            0
        }
        fn join(&self) -> i32 {
            self.0.send(true).unwrap();
            0
        }
    }
    #[test]
    fn seal_interrupts_published_group_and_rejects_late_creation() {
        let directory = Directory::default();
        let id = {
            let mut s = directory.lock();
            let network = HttpSession::new(s.executor().unwrap());
            s.register(network).unwrap()
        };
        let (tx, rx) = mpsc::channel();
        assert_eq!(directory.create_group(id, |_| Err(71)), Err(71));
        assert_eq!(directory.lock().profiles[&id].pending, 0);
        directory
            .create_group(id, |_| Ok(Arc::new(Probe(tx.clone()))))
            .unwrap();
        std::thread::scope(|scope| {
            let timeout = std::time::Duration::from_secs(5);
            let mut closer = None;
            let rejected = directory.create_group(id, |_| {
                closer = Some(scope.spawn(|| directory.seal(0)));
                assert!(!rx.recv_timeout(timeout).unwrap());
                assert!(rx.recv_timeout(timeout).unwrap());
                Ok(Arc::new(Probe(tx)))
            });
            assert_eq!(rejected, Err(ErrorCode::Closed as i32));
            assert!(!rx.recv_timeout(timeout).unwrap());
            assert!(rx.recv_timeout(timeout).unwrap());
            assert_eq!(closer.unwrap().join().unwrap(), Ok(0));
        });
        assert!(directory.lock().profiles[&id].groups.is_empty());
        directory.finish(0);
    }
}
