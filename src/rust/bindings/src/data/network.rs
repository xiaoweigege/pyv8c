//! Owner-local resource tickets. Transport sends only detached metadata and
//! bytes. A ticket remains cancellable until its delivery task actually runs.
use super::{Return, Session, xhr};
use pyv8c_web::{
    binary::Blob,
    http::{Request, Response},
};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    slice,
};

#[derive(Default)]
pub(crate) struct Resources {
    outbox: Vec<Command>,
    pending: BTreeMap<u64, Target>,
    ready: VecDeque<(u64, Outcome)>,
    pub(super) clients: HashMap<u64, xhr::Client>,
    pub(super) actions: HashMap<u64, xhr::Dispatch>,
}
struct Command {
    ticket: u64,
    meta: Vec<u8>,
    body: Option<Blob>,
}
#[derive(Copy, Clone)]
enum Target {
    Promise(Option<u64>, bool),
    Events(u64),
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Metadata {
    url: String,
    status: u16,
    status_text: String,
    headers: Vec<(String, String)>,
    redirected: bool,
    #[serde(rename = "type")]
    kind: String,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Failure {
    Network,
    Timeout,
}

#[derive(serde::Deserialize)]
struct Failed {
    error: Failure,
}
pub(super) type Outcome = Result<Response, Failure>;
pub(crate) const FETCH_FAILURE: &str = "Failed to fetch";

impl Resources {
    pub(crate) fn outgoing(&self) -> bool {
        !self.outbox.is_empty()
    }
    pub(crate) fn runnable(&self) -> bool {
        !self.ready.is_empty()
    }
    pub(crate) fn release(&mut self, handle: u64) {
        self.clients.remove(&handle);
    }
    pub(crate) fn pending_promises(&self) -> impl Iterator<Item = u64> + '_ {
        self.pending
            .iter()
            .filter_map(|(&id, target)| matches!(target, Target::Promise(..)).then_some(id))
    }
    pub(crate) fn retire(&mut self, commands: &mut Vec<(u64, Vec<u8>)>) {
        self.reset();
        commands.extend(self.outbox.drain(..).map(|cmd| (cmd.ticket, cmd.meta)));
    }
    pub(crate) fn reset(&mut self) {
        for id in self.pending.keys().copied().collect::<Vec<_>>() {
            self.cancel(id);
        }
        self.actions.clear();
        for client in self.clients.values_mut() {
            client.interrupt();
        }
    }
    pub(crate) fn cancel(&mut self, ticket: u64) {
        if self.pending.remove(&ticket).is_none() {
            return;
        }
        if let Some(i) = self.outbox.iter().position(|c| c.ticket == ticket) {
            self.outbox.remove(i);
        } else if let Some(i) = self.ready.iter().position(|(id, _)| *id == ticket) {
            self.ready.remove(i);
        } else {
            self.outbox.push(Command {
                ticket,
                meta: vec![],
                body: None,
            });
        }
    }
    fn enqueue(
        &mut self,
        id: u64,
        target: Target,
        request: Request,
        origin: &str,
        timeout_ms: u32,
    ) {
        self.pending.insert(id, target);
        let meta = serde_json::json!({"url":request.url,"origin":origin,"method":request.method,
            "headers":request.headers.entries(),"credentials":request.credentials,
            "mode":request.mode,"redirect":request.redirect,"timeout_ms":timeout_ms});
        self.outbox.push(Command {
            ticket: id,
            meta: meta.to_string().into_bytes(),
            body: request.body,
        });
    }
}

pub(crate) fn abort(session: &mut Session, signal: u64) -> Vec<(u32, u64)> {
    let mut tickets = vec![];
    for (&realm, t) in &mut session.timelines {
        let start = tickets.len();
        tickets.extend(t.resources.pending.iter().filter_map(|(&ticket, target)| {
            matches!(target,Target::Promise(Some(s),_) if *s==signal).then_some((realm, ticket))
        }));
        for &(_, ticket) in &tickets[start..] {
            t.resources.cancel(ticket);
        }
    }
    // One signal may span several windows; timeline HashMap order isn't observable order.
    tickets.sort_unstable_by_key(|&(_, ticket)| ticket);
    tickets
}

fn acquire(url: &str, method: &str, source: Option<Blob>) -> Outcome {
    let blob = source.filter(|_| method == "GET").ok_or(Failure::Network)?;
    Ok(Response::network(
        url.split('#').next().unwrap_or_default().into(),
        200,
        "OK".into(),
        vec![
            ("content-length".into(), blob.bytes().len().to_string()),
            ("content-type".into(), blob.mime().into()),
        ],
        blob,
        false,
        "basic",
    ))
}
fn submit(
    s: &mut Session,
    realm: u32,
    target: Target,
    request: Request,
    timeout_ms: u32,
) -> Option<u64> {
    let id = s.allocate_id();
    let t = s.timelines.get_mut(&realm)?;
    let origin = s
        .services
        .loading
        .origin(realm)
        .or_else(|| s.messages.worker().map(|w| w.origin.as_str()))
        .unwrap_or("null");
    if request.url.starts_with("blob:") {
        // Acquire while the URL still exists, then queue even local delivery.
        let result = acquire(
            &request.url,
            &request.method,
            t.object_urls.acquire(&request.url),
        );
        t.resources.pending.insert(id, target);
        t.resources.ready.push_back((id, result));
    } else {
        t.resources.enqueue(id, target, request, origin, timeout_ms);
    }
    Some(id)
}
pub(super) fn fetch(s: &mut Session, realm: u32, request: Request) -> Option<Return> {
    let signal = request.signal;
    if let Some(id) = signal
        && crate::events::aborted(s, id)
    {
        return Some(Return::RejectReason(id));
    }
    // Never claim that a response passed an integrity check we do not implement.
    if !request.integrity.is_empty() {
        return Some(Return::TypeError("Unsupported integrity metadata"));
    }
    let ticket = submit(
        s,
        realm,
        Target::Promise(signal, request.method == "HEAD"),
        request,
        0,
    )?;
    Some(Return::Pending(ticket, signal))
}
pub(super) fn send(
    s: &mut Session,
    realm: u32,
    id: u64,
    request: Request,
    timeout: u32,
) -> Option<u64> {
    submit(s, realm, Target::Events(id), request, timeout)
}

pub(crate) fn deliver(s: &mut Session, realm: u32) -> Option<(u64, super::result::DataReply)> {
    let resources = &mut s.timelines.get_mut(&realm)?.resources;
    let (ticket, outcome) = resources.ready.pop_front()?;
    let result = match resources.pending.remove(&ticket)? {
        Target::Promise(_, head) => match outcome {
            Ok(mut response) => {
                if head {
                    response.body = None;
                }
                Return::Object(s.insert(response.object()))
            }
            Err(_) => Return::TypeError(FETCH_FAILURE),
        },
        Target::Events(target) => xhr::complete(s, realm, target, ticket, outcome)?,
    };
    Some((ticket, result.lower(s, realm)?))
}

type Emit = unsafe extern "C" fn(*mut c_void, u64, *const u8, usize, *const u8, usize);
#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_resources(
    s: &mut Session,
    realm: u32,
    emit: Emit,
    data: *mut c_void,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        let load = &mut s.services.loading;
        for (ticket, meta, body) in s.messages.outgoing.drain(..) {
            unsafe {
                emit(
                    data,
                    ticket,
                    meta.as_ptr(),
                    meta.len(),
                    body.as_ptr(),
                    body.len(),
                )
            };
        }
        for (ticket, meta) in load.outgoing.drain(..) {
            unsafe { emit(data, ticket, meta.as_ptr(), meta.len(), std::ptr::null(), 0) };
        }
        for (&id, t) in &mut s.timelines {
            if load.root(id) != realm {
                continue;
            }
            // Sink only copies borrowed data to the owner batch. It cannot run JS or I/O.
            for cmd in t.resources.outbox.drain(..) {
                let bytes = cmd.body.as_ref().map(Blob::bytes).unwrap_or_default();
                unsafe {
                    emit(
                        data,
                        cmd.ticket,
                        cmd.meta.as_ptr(),
                        cmd.meta.len(),
                        bytes.as_ptr(),
                        bytes.len(),
                    );
                }
            }
        }
        true
    }))
    .unwrap_or(false)
}
#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_resource_complete(
    s: &mut Session,
    realm: u32,
    id: u64,
    meta: *const u8,
    len: usize,
    body: *const u8,
    size: usize,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if meta.is_null() || (size != 0 && body.is_null()) || len.max(size) > isize::MAX as usize {
            return false;
        }
        let bytes = unsafe { slice::from_raw_parts(meta, len) };
        let load = &mut s.services.loading;
        let payload = if size == 0 {
            &[]
        } else {
            unsafe { slice::from_raw_parts(body, size) }
        };
        if s.messages.complete(id, bytes) || load.complete(id, bytes, payload) {
            return true;
        }
        let Some((_, t)) = s
            .timelines
            .iter_mut()
            .find(|(rid, t)| load.root(**rid) == realm && t.resources.pending.contains_key(&id))
        else {
            return true;
        };
        let outcome = match serde_json::from_slice::<Metadata>(bytes) {
            Ok(r) => {
                let kind = match r.kind.as_str() {
                    "basic" => "basic",
                    "cors" => "cors",
                    "opaque" => "opaque",
                    "opaqueredirect" => "opaqueredirect",
                    _ => return false,
                };
                // The transport loan ends here. Subsequent readers share this
                // immutable backing until conversion to a writable JS buffer.
                Ok(Response::network(
                    r.url,
                    r.status,
                    r.status_text,
                    r.headers,
                    Blob::from_bytes(payload.to_vec(), ""),
                    r.redirected,
                    kind,
                ))
            }
            Err(_) => match serde_json::from_slice::<Failed>(bytes) {
                Ok(failure) => Err(failure.error),
                Err(_) => return false,
            },
        };
        t.resources.ready.push_back((id, outcome));
        true
    }))
    .unwrap_or(false)
}
