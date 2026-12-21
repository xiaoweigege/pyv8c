//! Owner-side handoff: only detached bytes, tickets and generation numbers
//! reach the transport. An I/O completion wakes the existing command channel;
//! only the owner may publish it to the engine's task source.
#[cfg(feature = "navigation")]
use super::{Cancel, Instant, Message, State};
use super::{Network, Session, Shared};
#[cfg(feature = "navigation")]
use pyv8c_core::{FetchOptions, FetchResponse, Request};
#[cfg(feature = "navigation")]
use std::{sync::Arc, time::Duration};

const FAILED: &[u8] = br#"{"error":"network"}"#;

pub(super) fn drain(session: &Session, shared: &Shared, network: Option<&Network>) -> bool {
    let Some(commands) = session.resources() else {
        return false;
    };
    if commands.is_empty() || shared.lock().unwrap().pending.is_none() {
        return false;
    }
    for cmd in commands {
        if cmd.meta.is_empty() {
            #[cfg(feature = "navigation")]
            if let Some(cancel) = shared.lock().unwrap().resources.remove(&cmd.ticket) {
                cancel.cancel();
            }
            continue;
        }
        #[cfg(feature = "navigation")]
        if let Some(net) = network
            && let Some((request, policy, deadline)) = decode(&cmd.meta, cmd.body)
        {
            let id = cmd.ticket;
            let cancel = Cancel::new();
            let generation = {
                let mut state = shared.lock().unwrap();
                if state.pending.is_none() || state.resources.contains_key(&id) {
                    return false;
                }
                state.resources.insert(id, cancel.clone());
                state.generation
            };
            let weak = Arc::downgrade(shared);
            let submitted = net.submit_fetch(request, policy, deadline, cancel, move |result| {
                let Some(shared) = weak.upgrade() else { return };
                let delivery =
                    Delivery::new(id, generation, result.ok(), Instant::now() >= deadline);
                let state = shared.lock().unwrap();
                if state.generation == generation
                    && state.resources.contains_key(&id)
                    && let Some(pending) = &state.pending
                {
                    let _ = pending.send(Message::Resource(delivery));
                }
            });
            if submitted.is_ok() {
                continue;
            }
            shared.lock().unwrap().resources.remove(&id);
        }
        #[cfg(not(feature = "navigation"))]
        let _ = (network, cmd.body);
        if !session.resource_complete(cmd.ticket, FAILED, &[]) {
            return false;
        }
    }
    true
}

#[cfg(feature = "navigation")]
fn decode(meta: &[u8], body: Vec<u8>) -> Option<(Request, FetchOptions, Instant)> {
    let mut m: serde_json::Value = serde_json::from_slice(meta).ok()?;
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
    Some((request, options, deadline))
}

#[cfg(feature = "navigation")]
impl State {
    pub(super) fn retire_resources(&mut self) {
        for (_, cancel) in self.resources.drain() {
            cancel.cancel();
        }
    }
}

#[cfg(feature = "navigation")]
pub(super) struct Delivery {
    id: u64,
    generation: u64,
    meta: Vec<u8>,
    body: Vec<u8>,
}
#[cfg(feature = "navigation")]
impl Delivery {
    fn new(id: u64, generation: u64, result: Option<FetchResponse>, expired: bool) -> Self {
        let (meta, body) = if expired {
            (br#"{"error":"timeout"}"#.to_vec(), Vec::new())
        } else if let Some(fetched) = result {
            let response = fetched.response;
            // HTTP field values are ByteStrings, not UTF-8 strings.
            let headers = response
                .headers
                .into_iter()
                .map(|(key, value)| (key, value.into_iter().map(char::from).collect::<String>()))
                .collect::<Vec<_>>();
            let meta = serde_json::json!({
                "url": response.url, "status": response.status, "statusText": fetched.status_text,
                "type": fetched.kind, "headers": headers, "redirected": fetched.redirected,
            });
            (meta.to_string().into_bytes(), response.body)
        } else {
            (FAILED.to_vec(), Vec::new())
        };
        Self {
            id,
            generation,
            meta,
            body,
        }
    }

    pub(super) fn finish(self, session: &Session, shared: &Shared) -> bool {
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
