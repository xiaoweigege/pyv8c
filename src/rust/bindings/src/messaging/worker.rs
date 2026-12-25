use super::*;
use crate::data::{Arg, Return};
use crate::diagnostics::{Reporter, runtime_log};
use pyv8c_web::{Action, events, http::resolve};

pub(crate) fn create(s: &mut Session, realm: u32, arguments: &[Arg<'_>]) -> Option<Return> {
    let (raw, name, kind, credentials) = match arguments {
        [Arg::Text(url)] => (
            String::from_utf16_lossy(url),
            String::new(),
            "classic",
            "same-origin",
        ),
        [
            Arg::Text(url),
            Arg::Enum(credentials),
            Arg::Text(name),
            Arg::Enum(worker_type),
        ] => {
            let credentials = match credentials {
                0 => "omit",
                1 => "same-origin",
                2 => "include",
                _ => return Some(Return::TypeError("Invalid worker credentials mode")),
            };
            let kind = match worker_type {
                0 => "classic",
                1 => "module",
                _ => return Some(Return::TypeError("Invalid worker type")),
            };
            (
                String::from_utf16_lossy(url),
                String::from_utf16_lossy(name),
                kind,
                credentials,
            )
        }
        _ => return Some(Return::TypeError("Invalid worker URL")),
    };
    if kind != "classic" {
        return Some(Return::TypeError("Module workers are not supported"));
    }
    let base = s
        .timelines
        .get(&realm)
        .and_then(|t| t.window)
        .and_then(|(_, doc)| s.services.base_uri(doc))
        .or_else(|| s.messages.worker().map(|w| w.url.clone()))?;
    let url = match resolve(&raw, Some(&base)) {
        Ok(url) => url,
        Err(_) => return Some(Return::TypeError("Invalid worker URL")),
    };
    if !matches!(url.scheme(), "http" | "https" | "blob" | "data") {
        return Some(Return::TypeError("Unsupported worker URL scheme"));
    }
    let origin = s
        .services
        .loading
        .serialized_origin(realm)
        .or_else(|| s.messages.worker().map(|w| w.origin.as_str()))
        .unwrap_or("null")
        .to_owned();
    let referrer = s
        .services
        .loading
        .referrer(realm)
        .unwrap_or(&base)
        .to_owned();
    if matches!(url.scheme(), "http" | "https") && url.origin().ascii_serialization() != origin {
        return Some(Return::TypeError("Worker script must be same-origin"));
    }
    let mut body = Vec::new();
    let inline = match url.scheme() {
        "blob" => {
            let blob = s
                .timelines
                .get_mut(&realm)?
                .object_urls
                .acquire(url.as_str())?;
            body.extend_from_slice(blob.bytes());
            true
        }
        "data" => {
            let value = url.as_str().strip_prefix("data:")?;
            let (mime, data) = value.split_once(',')?;
            body = if mime.ends_with(";base64") {
                decode_base64(data)?
            } else {
                decode_percent(data)?
            };
            true
        }
        _ => false,
    };
    let object = publish(s, events::target_for("Worker"))?;
    runtime_log!(Reporter::for_session(s), 1, "worker.create.requested", {"realm":realm,"handle":object.handle,"url":pyv8c_web::http::diagnostic_url(url.as_str()),"inline":inline,"kind":kind});
    let endpoint = broker().pair(Some(WorkerInfo {
        url: url.to_string(),
        name: name.clone(),
        origin: origin.clone(),
    }));
    s.messages.bind_worker(realm, object.handle, endpoint ^ 1);
    let ticket = s.allocate_id();
    s.messages.worker_ticket(ticket, object.handle);
    s.messages.outgoing.push(crate::resources::Command {
        ticket,
        kind: crate::resource_abi::WORKER,
        flags: if inline {
            crate::resource_abi::INLINE
        } else {
            0
        },
        url: url.into(),
        worker_id: endpoint,
        referrer,
        credentials: credentials.to_owned(),
        body: Some(pyv8c_web::binary::Blob::from_bytes(body, "")),
        ..Default::default()
    });
    Some(Return::Bound(object.handle))
}

pub(crate) fn operation(
    s: &mut Session,
    owner: &str,
    key: &str,
    action: Action,
    receiver: u64,
    realm: u32,
) -> Option<Return> {
    match (owner, key, action) {
        ("MessageChannel", "constructor", Action::Construct) => State::create_channel(s, realm),
        ("MessageChannel", "port1", Action::Get) => State::port(s, receiver, 0),
        ("MessageChannel", "port2", Action::Get) => State::port(s, receiver, 1),
        ("MessagePort", "start", Action::Method) => {
            s.messages.start(receiver);
            Some(Return::Undefined)
        }
        ("MessagePort", "close", Action::Method) => {
            s.messages.close_port(receiver);
            Some(Return::Undefined)
        }
        ("Worker", "terminate", Action::Method) => {
            runtime_log!(Reporter::for_session(s), 1, "worker.terminate.requested", {"realm":realm,"handle":receiver});
            s.messages.release(receiver);
            Some(Return::Undefined)
        }
        ("DedicatedWorkerGlobalScope" | "WorkerGlobalScope", "close", Action::Method) => {
            runtime_log!(Reporter::for_session(s), 1, "worker.close.requested", {"realm":realm});
            s.messages.close();
            Some(Return::Undefined)
        }
        _ => None,
    }
}

fn decode_percent(value: &str) -> Option<Vec<u8>> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let digits = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(digits, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Some(out)
}
fn decode_base64(value: &str) -> Option<Vec<u8>> {
    fn digit(b: u8) -> Option<u8> {
        Some(match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => return None,
            _ => return None,
        })
    }
    let bytes = value
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect::<Vec<_>>();
    let (chunks, tail) = bytes.as_chunks::<4>();
    if !tail.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(chunks.len() * 3);
    for (n, chunk) in chunks.iter().enumerate() {
        let a = digit(chunk[0])? as u32;
        let b = digit(chunk[1])? as u32;
        let c = if chunk[2] == b'=' {
            0
        } else {
            digit(chunk[2])? as u32
        };
        let d = if chunk[3] == b'=' {
            0
        } else {
            digit(chunk[3])? as u32
        };
        out.push(((a << 2) | (b >> 4)) as u8);
        if chunk[2] != b'=' {
            out.push(((b << 4) | (c >> 2)) as u8);
        }
        if chunk[3] != b'=' {
            out.push(((c << 6) | d) as u8);
        }
        if n + 1 < chunks.len() && (chunk[2] == b'=' || chunk[3] == b'=') {
            return None;
        }
    }
    Some(out)
}
