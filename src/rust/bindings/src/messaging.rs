//! Owner-local handles never identify an object on another thread. Message
//! channels, workers and Window delivery share the same port task source.
mod broker;
mod delivery;
mod worker;
use crate::{
    call::Session,
    data::{DataObject, Return, publish},
};
use broker::{Notify, Packet, Queue, Wake, broker};
use pyv8c_web::{Object, events, http::resolve};
use std::{
    collections::{HashMap, HashSet},
    ffi::c_void,
    sync::Arc,
};
pub(crate) use worker::{create, operation};

pub(crate) struct WorkerInfo {
    pub url: String,
    pub name: String,
    pub origin: String,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Port,
    Worker,
    Global,
}
#[derive(Clone, Copy)]
struct Binding {
    realm: u32,
    endpoint: u64,
    kind: Kind,
    started: bool,
}
pub(crate) struct State {
    wake: Wake,
    worker: Option<(u64, WorkerInfo)>,
    closed: bool,
    handles: HashMap<u64, Binding>,
    channels: HashMap<u64, [u64; 2]>,
    queues: HashMap<u32, Arc<Queue>>,
    windows: HashMap<u32, u64>,
    worker_tickets: HashMap<u64, (u64, u64)>,
    finished_workers: HashSet<u64>,
    pub(crate) event_meta: HashMap<u64, EventMeta>,
    leases: HashMap<u64, delivery::Lease>,
    pub outgoing: Vec<(u64, Vec<u8>, Vec<u8>)>,
}
pub(crate) struct EventMeta {
    pub origin: Vec<u16>,
    pub source: u64,
}
impl State {
    pub fn new(
        worker_id: u64,
        worker_url: Option<&str>,
        wake: Option<Notify>,
        data: *mut c_void,
    ) -> Option<Self> {
        let worker = if worker_id == 0 {
            None
        } else {
            let mut info = broker().claim(worker_id)?;
            if let Some(url) = worker_url {
                info.url = url.to_owned();
            }
            Some((worker_id, info))
        };
        Some(Self {
            wake: Wake(wake, data as usize),
            worker,
            closed: false,
            handles: Default::default(),
            channels: Default::default(),
            queues: Default::default(),
            windows: Default::default(),
            event_meta: Default::default(),
            leases: Default::default(),
            worker_tickets: Default::default(),
            finished_workers: Default::default(),
            outgoing: Vec::new(),
        })
    }
    pub fn worker(&self) -> Option<&WorkerInfo> {
        self.worker.as_ref().map(|(_, info)| info)
    }
    pub fn close(&mut self) {
        self.closed = true;
    }
    pub fn open(&mut self, realm: u32, handle: u64) {
        if let Some((endpoint, _)) = self.worker {
            self.bind(realm, handle, endpoint, Kind::Global);
        }
    }
    pub fn bind_worker(&mut self, realm: u32, target: u64, endpoint: u64) {
        self.bind(realm, target, endpoint, Kind::Worker);
    }
    pub fn worker_ticket(&mut self, ticket: u64, target: u64, endpoint: u64) {
        self.worker_tickets.insert(ticket, (target, endpoint));
    }
    pub fn complete(&mut self, ticket: u64, meta: &[u8]) -> bool {
        let Some((target, _)) = self.worker_tickets.remove(&ticket) else {
            return false;
        };
        let error = serde_json::from_slice::<serde_json::Value>(meta)
            .ok()
            .and_then(|v| v.get("error").and_then(|e| e.as_bool()))
            .unwrap_or(true);
        self.finished_workers.insert(target);
        if error && let Some(binding) = self.handles.get(&target) {
            broker().send(
                binding.endpoint,
                Packet {
                    finish: Some(true),
                    ..Default::default()
                },
            );
        }
        let realm = self.handles.get(&target).map_or(0, |b| b.realm);
        if !self.runnable(realm) {
            self.finished_workers.remove(&target);
            self.release_finished(target);
        }
        true
    }
    fn release_finished(&mut self, target: u64) {
        if let Some(b) = self.handles.remove(&target) {
            broker().discard(vec![b.endpoint, b.endpoint ^ 1]);
            if let Some(queue) = self.queues.get(&b.realm) {
                queue.cancel(target, b.endpoint);
            }
        }
    }
    pub fn closed(&self) -> bool {
        self.closed
    }
    fn bind(&mut self, realm: u32, target: u64, endpoint: u64, kind: Kind) {
        self.handles.insert(
            target,
            Binding {
                realm,
                endpoint,
                kind,
                started: false,
            },
        );
        if kind != Kind::Port {
            self.start(target);
        }
    }
    pub fn start(&mut self, target: u64) -> bool {
        let Some(binding) = self.handles.get_mut(&target) else {
            return false;
        };
        if binding.started {
            return false;
        }
        binding.started = true;
        let queue = self.queues.entry(binding.realm).or_default().clone();
        broker().connect(binding.endpoint, target, queue, self.wake);
        true
    }
    fn window(&mut self, realm: u32) -> u64 {
        if let Some(id) = self.windows.get(&realm) {
            return *id;
        }
        let endpoint = broker().pair(None);
        broker().discard(vec![endpoint ^ 1]);
        let queue = self.queues.entry(realm).or_default().clone();
        broker().connect(endpoint, 0, queue, self.wake);
        self.windows.insert(realm, endpoint);
        endpoint
    }
    pub fn runnable(&self, realm: u32) -> bool {
        self.queues.get(&realm).is_some_and(|q| q.ready())
    }
    pub fn next_delivery(&self, realm: u32) -> Option<u64> {
        self.queues.get(&realm)?.next().map(|(target, _)| target)
    }
    pub fn channel(&mut self, id: u64, realm: u32, ports: [u64; 2]) {
        self.channels.insert(id, ports);
        let first = broker().pair(None);
        for (index, handle) in ports.into_iter().enumerate() {
            self.bind(realm, handle, first ^ index as u64, Kind::Port);
        }
    }
    pub fn create_channel(s: &mut Session, realm: u32) -> Option<Return> {
        if !s.timelines.contains_key(&realm) {
            return Some(Return::TypeError("Invalid channel realm"));
        }
        let channel = s.insert(Object::placeholder("MessageChannel", false));
        let first = s.insert(events::target_for("MessagePort"));
        let second = s.insert(events::target_for("MessagePort"));
        s.messages.channel(channel, realm, [first, second]);
        Some(Return::Object(channel))
    }
    pub fn port(s: &Session, channel: u64, index: usize) -> Option<Return> {
        Some(Return::Object(
            *s.messages.channels.get(&channel)?.get(index)?,
        ))
    }
    pub fn release(&mut self, id: u64) {
        self.channels.remove(&id);
        self.event_meta.remove(&id);
        self.finished_workers.remove(&id);
        self.leases.remove(&id);
        if let Some(b) = self.handles.remove(&id) {
            if b.kind == Kind::Worker {
                let ticket = self
                    .worker_tickets
                    .iter()
                    .find_map(|(&ticket, (handle, _))| (*handle == id).then_some(ticket));
                if let Some(ticket) = ticket {
                    self.worker_tickets.remove(&ticket);
                    self.finished_workers.remove(&id);
                    if let Some(i) = self.outgoing.iter().position(|c| c.0 == ticket) {
                        self.outgoing.remove(i);
                    } else {
                        self.outgoing.push((ticket, vec![], vec![]));
                    }
                }
                broker().discard(vec![b.endpoint, b.endpoint ^ 1]);
                if let Some(queue) = self.queues.get(&b.realm) {
                    queue.cancel(id, b.endpoint);
                }
            } else {
                broker().discard(vec![b.endpoint]);
                if let Some(queue) = self.queues.get(&b.realm) {
                    queue.cancel(id, b.endpoint);
                }
            }
        }
    }
    pub fn retire(&mut self, realm: u32) {
        let ids = self
            .handles
            .iter()
            .filter_map(|(&id, b)| (b.realm == realm).then_some(id))
            .collect::<Vec<_>>();
        for id in ids {
            self.release(id);
        }
        if let Some(id) = self.windows.remove(&realm) {
            broker().discard(vec![id]);
        }
        self.queues.remove(&realm);
    }
}
impl Drop for State {
    fn drop(&mut self) {
        if self.handles.is_empty() && self.windows.is_empty() && self.worker.is_none() {
            return;
        }
        let mut ids = Vec::from_iter(self.windows.values().copied());
        for binding in self.handles.values() {
            ids.push(binding.endpoint);
            if binding.kind == Kind::Worker {
                ids.push(binding.endpoint ^ 1);
            }
        }
        if let Some((id, _)) = self.worker.take() {
            ids.push(id);
        }
        broker().discard(ids);
    }
}

type Failure = (&'static str, &'static str);
const DETACHED: Failure = (
    "DataCloneError",
    "MessagePort is already detached or duplicated",
);
pub(crate) fn valid_port(s: &Session, h: u64) -> bool {
    s.messages
        .handles
        .get(&h)
        .is_some_and(|b| b.kind == Kind::Port)
}
pub(crate) fn reserve_local(s: &mut Session, realm: u32) -> Option<DataObject> {
    s.timelines.get(&realm)?;
    publish(s, events::target_for("MessagePort"))
}
fn take(s: &mut Session, ports: &[u64]) -> Result<Vec<u64>, Failure> {
    if ports.is_empty() {
        return Ok(Vec::new());
    }
    let mut unique = HashSet::new();
    if ports
        .iter()
        .any(|&h| !valid_port(s, h) || !unique.insert(h))
    {
        return Err(DETACHED);
    }
    let mut bus = broker();
    Ok(ports
        .iter()
        .map(|id| {
            let b = s.messages.handles.remove(id).unwrap();
            bus.detach(b.endpoint);
            b.endpoint
        })
        .collect())
}
pub(crate) fn commit_local(
    s: &mut Session,
    realm: u32,
    ports: &[u64],
    new_ports: &[DataObject],
) -> Result<(), Failure> {
    if new_ports.len() != ports.len() || !s.timelines.contains_key(&realm) {
        return Err(DETACHED);
    }
    for (endpoint, obj) in take(s, ports)?.into_iter().zip(new_ports) {
        s.messages.bind(realm, obj.handle, endpoint, Kind::Port);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn post(
    s: &mut Session,
    receiver: u64,
    realm: u32,
    caller: u32,
    target_origin: Option<&str>,
    source_origin: &str,
    bytes: Vec<u8>,
    objects: Vec<Object>,
    ports: &[u64],
) -> Result<(), Failure> {
    if ports.contains(&receiver) {
        return Err(("DataCloneError", "Cannot transfer the source port"));
    }
    let mut packet = Packet {
        bytes,
        objects,
        ..Default::default()
    };
    let dest = if let Some(expected) = target_origin {
        let destination = s
            .timelines
            .iter()
            .find_map(|(&id, t)| {
                t.window
                    .and_then(|(global, _)| (global == receiver).then_some(id))
            })
            .unwrap_or(realm);
        let load = &s.services.loading;
        let from = source_origin;
        let allow = match expected {
            "*" => true,
            "/" => load.same_origin(caller, destination),
            value => {
                let requested = resolve(value, None)
                    .map_err(|_| ("SyntaxError", "Invalid target origin"))?
                    .origin()
                    .ascii_serialization();
                if requested == "null" {
                    return Err(("SyntaxError", "Invalid target origin"));
                }
                load.serialized_origin(destination) == Some(requested.as_str())
            }
        };
        packet.origin = from.into();
        packet.source = caller;
        if allow && s.timelines.contains_key(&realm) {
            Some(s.messages.window(destination))
        } else {
            None
        }
    } else {
        packet.origin = source_origin.to_owned();
        packet.source = caller;
        s.messages.handles.get(&receiver).map(|h| h.endpoint ^ 1)
    };
    packet.ports = take(s, ports)?;
    if let Some(dest) = dest {
        broker().send(dest, packet);
    } else if !packet.ports.is_empty() {
        broker().discard(packet.ports);
    }
    Ok(())
}
