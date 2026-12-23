//! Owner-side handoff: only detached bytes, tickets and generation numbers
//! reach the transport. An I/O completion wakes the existing command channel;
//! only the owner may publish it to the engine's task source.
#[cfg(feature = "navigation")]
use super::{Cancel, Instant, Message, State, worker};
use super::{Session, Settings, Shared};
#[cfg(feature = "navigation")]
use pyv8c_core::{DocumentResource, FetchOptions, FetchResponse, Request};
#[cfg(feature = "navigation")]
use std::{sync::Arc, time::Duration};

const FAILED: &[u8] = br#"{"error":"network"}"#;

#[cfg(feature = "navigation")]
pub(super) enum Ticket {
    Loading(Cancel),
    Worker(Shared),
}
#[cfg(feature = "navigation")]
impl Ticket {
    pub(super) fn cancel(self) {
        match self {
            Self::Loading(cancel) => cancel.cancel(),
            Self::Worker(owner) => State::stop(&owner),
        }
    }
}

pub(super) fn drain(session: &Session, shared: &Shared, settings: &Settings) -> bool {
    #[cfg(not(feature = "navigation"))]
    let _ = settings;
    let Some(commands) = session.resources() else {
        return false;
    };
    if commands.is_empty() || shared.lock().unwrap().pending.is_none() {
        return false;
    }
    for cmd in commands {
        if cmd.meta.is_empty() {
            #[cfg(feature = "navigation")]
            if let Some(resource) = shared.lock().unwrap().resources.remove(&cmd.ticket) {
                resource.cancel();
            }
            continue;
        }
        #[cfg(feature = "navigation")]
        if let Some(net) = &settings.network
            && let Some(work) = decode(&cmd.meta, cmd.body)
        {
            let id = cmd.ticket;
            let cancel = Cancel::new();
            let (generation, deadline) = {
                let mut state = shared.lock().unwrap();
                if state.pending.is_none() || state.resources.contains_key(&id) {
                    return false;
                }
                let deadline = match &work {
                    Work::Fetch(_, _, deadline) => *deadline,
                    Work::Worker(..) => Instant::now() + Duration::from_secs(300),
                    Work::Resource(..) => {
                        if let Some(load) = &state.loading {
                            // Discard any stale outgoing work until CancelLoad
                            // reaches the owner; never start a fresh transport.
                            if !state.current(load.id) {
                                continue;
                            }
                            load.deadline
                        } else {
                            Instant::now() + Duration::from_secs(300)
                        }
                    }
                };
                state.resources.insert(id, Ticket::Loading(cancel.clone()));
                (state.generation, deadline)
            };
            if let Work::Worker(entry) = work {
                if !entry.submit(shared, settings, id, generation, deadline, cancel) {
                    shared.lock().unwrap().resources.remove(&id);
                    if !session.resource_complete(id, worker::ERROR, &[]) {
                        return false;
                    }
                }
                continue;
            }
            let document_resource = matches!(work, Work::Resource(..));
            let weak = Arc::downgrade(shared);
            let reply = move |result: Result<FetchResponse, pyv8c_core::HttpError>| {
                let Some(shared) = weak.upgrade() else { return };
                let delivery = Delivery::new(
                    id,
                    generation,
                    result.ok(),
                    Instant::now() >= deadline,
                    document_resource,
                );
                let state = shared.lock().unwrap();
                if state.generation == generation
                    && state.resources.contains_key(&id)
                    && let Some(pending) = &state.pending
                {
                    let _ = pending.send(Message::Resource(delivery));
                }
            };
            let submitted = match work {
                Work::Worker(_) => unreachable!(),
                Work::Fetch(request, policy, _) => {
                    net.submit_fetch(request, policy, deadline, cancel, reply)
                }
                Work::Resource(resource, parent) => {
                    net.submit_resource(resource, &parent, deadline, cancel, reply)
                }
            };
            if submitted.is_ok() {
                continue;
            }
            shared.lock().unwrap().resources.remove(&id);
        }
        #[cfg(not(feature = "navigation"))]
        let _ = cmd.body;
        if !session.resource_complete(cmd.ticket, FAILED, &[]) {
            return false;
        }
    }
    true
}

#[cfg(feature = "navigation")]
enum Work {
    Fetch(Request, FetchOptions, Instant),
    Resource(DocumentResource, String),
    Worker(worker::Entry),
}

#[cfg(feature = "navigation")]
fn decode(meta: &[u8], body: Vec<u8>) -> Option<Work> {
    let mut m: serde_json::Value = serde_json::from_slice(meta).ok()?;
    if let Some(destination) = m.get("destination") {
        let parent = m["referrer"].as_str()?.to_owned();
        let url = || Some(m["url"].as_str()?.to_owned());
        let resource = match destination.as_str()? {
            "worker" => {
                return Some(Work::Worker(worker::Entry {
                    id: m["id"].as_u64().filter(|&id| id != 0)?,
                    url: url()?,
                    referrer: parent,
                    source: m["inline"].as_bool()?.then_some(body),
                    credentials: m["credentials"].as_str()?.to_owned(),
                }));
            }
            "script" => DocumentResource::Script(url()?),
            "style" => DocumentResource::Style(url()?),
            "document" => match m["srcdoc"].as_str() {
                Some(source) => DocumentResource::Srcdoc(source.to_owned()),
                None => DocumentResource::Frame(url()?),
            },
            _ => return None,
        };
        return Some(Work::Resource(resource, parent));
    }
    let timeout = m["timeout_ms"]
        .as_u64()
        .filter(|t| *t != 0)
        .unwrap_or(300_000);
    let deadline = Instant::now().checked_add(Duration::from_millis(timeout))?;
    let request = Request {
        url: m["url"].as_str()?.to_owned(),
        method: m["method"].as_str()?.to_owned(),
        headers: serde_json::from_value(m.get_mut("headers")?.take()).ok()?,
        body,
    };
    let options = FetchOptions::new(
        m["origin"].as_str()?,
        m["mode"].as_str()?,
        m["credentials"].as_str()?,
        m["redirect"].as_str()?,
    )
    .ok()?;
    Some(Work::Fetch(request, options, deadline))
}

#[cfg(feature = "navigation")]
impl State {
    pub(super) fn retire_resources(&mut self) {
        for (_, resource) in self.resources.drain() {
            resource.cancel();
        }
    }
}

#[cfg(feature = "navigation")]
pub(super) struct Delivery {
    id: u64,
    generation: u64,
    worker: Option<u64>,
    meta: Vec<u8>,
    body: Vec<u8>,
}
#[cfg(feature = "navigation")]
impl Delivery {
    fn new(
        id: u64,
        generation: u64,
        result: Option<FetchResponse>,
        expired: bool,
        document_resource: bool,
    ) -> Self {
        let (meta, body) = if expired {
            (br#"{"error":"timeout"}"#.to_vec(), Vec::new())
        } else if let Some(fetched) = result {
            let response = fetched.response;
            let meta = if document_resource {
                // Document consumers only need the final URL and status;
                // raw HTTP headers (including Set-Cookie) stay in the transport.
                serde_json::json!({"url":response.url,"status":response.status})
            } else {
                // HTTP field values are ByteStrings, not UTF-8 strings.
                let headers = response
                    .headers
                    .into_iter()
                    .map(|(key, value)| {
                        (key, value.into_iter().map(char::from).collect::<String>())
                    })
                    .collect::<Vec<_>>();
                serde_json::json!({
                    "url": response.url, "status": response.status, "statusText": fetched.status_text,
                    "type": fetched.kind, "headers": headers, "redirected": fetched.redirected,
                })
            };
            (meta.to_string().into_bytes(), response.body)
        } else {
            (FAILED.to_vec(), Vec::new())
        };
        Self {
            id,
            generation,
            worker: None,
            meta,
            body,
        }
    }

    pub(super) fn worker(id: u64, generation: u64, worker: u64, success: bool) -> Message {
        Message::Resource(Self {
            id,
            generation,
            worker: Some(worker),
            meta: if success {
                br#"{"error":false}"#.to_vec()
            } else {
                worker::ERROR.to_vec()
            },
            body: Vec::new(),
        })
    }

    pub(super) fn finish(self, session: &Session, shared: &Shared) -> bool {
        // The exit notification is sent after the Isolate and all child
        // owners are gone. Reap even if navigation retired this ticket.
        if let Some(id) = self.worker {
            let worker = shared.lock().unwrap().workers.remove(&id);
            if let Some(worker) = worker {
                let _ = worker.thread.join();
            }
        }
        let mut state = shared.lock().unwrap();
        if state.pending.is_none() {
            return false;
        }
        if state.generation != self.generation || state.resources.remove(&self.id).is_none() {
            return true;
        }
        drop(state);
        session.resource_complete(self.id, &self.meta, &self.body)
    }
}
