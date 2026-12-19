//! Request ownership. V8 retains the JS resolver and arbitrary abort reason only.
use std::collections::BTreeMap;
pub fn supports_init(method: &[u8], flags: u32) -> bool {
    const METHOD: u32 = 1;
    flags & !METHOD == 0 && (flags & METHOD == 0 || method.eq_ignore_ascii_case(b"GET"))
}
pub struct SignalState {
    pub id: u64,
    pub aborted: bool,
}
impl SignalState {
    pub fn active(&self) -> u64 {
        if self.aborted { 0 } else { self.id }
    }
    pub fn abort(&mut self) -> bool {
        !std::mem::replace(&mut self.aborted, true)
    }
}
pub struct ResponseState {
    pub status: u32,
    pub url: Vec<u8>,
    pub body: Vec<u8>,
    pub used: bool,
}
impl ResponseState {
    pub fn consume(&mut self) -> Option<&[u8]> {
        (!std::mem::replace(&mut self.used, true)).then_some(&self.body)
    }
}
#[derive(Default)]
pub(crate) struct Fetches {
    next: u64,
    requests: BTreeMap<u64, Request>,
}
struct Request {
    realm: u64,
    signal: u64,
    failed: Option<bool>,
}
impl Fetches {
    pub fn signal(&mut self) -> u64 {
        self.next = self.next.saturating_add(1);
        self.next
    }
    pub fn register(&mut self, id: u64, realm: u64, signal: u64) {
        self.requests.insert(
            id,
            Request {
                realm,
                signal,
                failed: None,
            },
        );
    }
    pub fn complete(&mut self, id: u64, failed: bool) -> bool {
        if let Some(r) = self.requests.get_mut(&id) {
            if r.failed.is_some() {
                return false;
            }
            r.failed = Some(failed);
            true
        } else {
            false
        }
    }
    pub fn settle(&mut self, id: u64, abort: bool) -> u64 {
        if !abort && self.requests.get(&id).is_some_and(|r| r.failed.is_none()) {
            return 0;
        }
        match self.requests.remove(&id) {
            None => 0,
            Some(_) if abort => 3,
            Some(r) if r.failed == Some(true) => 2,
            Some(_) => 1,
        }
    }
    pub fn matching(&self, realm: u64, signal: u64) -> u64 {
        self.requests
            .iter()
            .find(|(_, r)| (realm == 0 || r.realm == realm) && (signal == 0 || r.signal == signal))
            .map_or(0, |(&id, _)| id)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn request_policy_rejects_unimplemented_options() {
        assert!(supports_init(b"", 0));
        assert!(supports_init(b"get", 1));
        assert!(!supports_init(b"POST", 1));
        assert!(!supports_init(b"GET", 3));
    }
    #[test]
    fn abort_before_delivery_is_terminal() {
        let mut f = Fetches::default();
        let id = f.signal();
        f.register(1, 5, id);
        f.register(2, 6, 0);
        assert_eq!(f.settle(1, false), 0);
        assert!(f.complete(1, false));
        assert!(!f.complete(1, true));
        assert_eq!(f.matching(0, id), 1);
        assert_eq!(f.settle(1, true), 3);
        assert!(!f.complete(1, false));
        assert_eq!(f.settle(1, false), 0);
        assert_eq!(f.matching(6, 0), 2);
    }
}
