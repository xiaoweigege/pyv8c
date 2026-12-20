//! Bounded private HTTP cache. No cache lock spans an await or a Python call.
use super::{
    policy::{Request, single},
    preflight::{Partition, tokens},
};
use crate::error::ErrorCode;
use bytes::Bytes;
use http::HeaderMap;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::{Instant, SystemTime},
};
type Headers = Vec<(String, String)>;
const CAPACITY: usize = 32 * 1024 * 1024;

#[derive(Default)]
struct Directives {
    no_store: bool,
    no_cache: bool,
    max_age: Option<u64>,
}
fn seconds(value: &str) -> Option<u64> {
    let value = value.trim_matches('"');
    value
        .bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| value.parse().ok())
        .flatten()
}
impl Directives {
    fn parse<'a>(values: impl Iterator<Item = &'a str>) -> Self {
        let mut d = Self::default();
        for v in values.flat_map(|v| v.split(',')) {
            let (name, value) = v.trim().split_once('=').unwrap_or((v.trim(), ""));
            match name.trim().to_ascii_lowercase().as_str() {
                "no-store" => d.no_store = true,
                "no-cache" => d.no_cache = true,
                "max-age" => {
                    if d.max_age.is_some() {
                        d.no_cache = true;
                    }
                    d.max_age = Some(seconds(value.trim()).unwrap_or(0));
                }
                _ => {}
            }
        }
        d
    }
}
#[derive(PartialEq)]
struct Key {
    url: String,
    partition: Partition,
    cookie: Vec<String>,
}
fn values(headers: &Headers, name: &str) -> Vec<String> {
    headers
        .iter()
        .filter(|(k, _)| k == name)
        .map(|(_, v)| v.clone())
        .collect()
}
struct Prepared {
    vary: Vec<(String, Vec<String>)>,
    headers: HeaderMap,
    age: u64,
    lifetime: u64,
    size: usize,
}
struct Entry {
    sequence: u64,
    key: Key,
    vary: Vec<(String, Vec<String>)>,
    headers: HeaderMap,
    body: Bytes,
    received: Instant,
    age: u64,
    lifetime: u64,
    size: usize,
}
fn date(h: &HeaderMap, name: &str) -> Option<SystemTime> {
    httpdate::parse_http_date(h.get(name)?.to_str().ok()?).ok()
}
impl Entry {
    fn matches(&self, key: &Key, h: &Headers) -> bool {
        self.key == *key
            && self.vary.iter().all(|(k, v)| {
                h.iter()
                    .filter(|(name, _)| name == k)
                    .map(|(_, value)| value)
                    .eq(v.iter())
            })
    }
    fn age(&self) -> u64 {
        self.age.saturating_add(self.received.elapsed().as_secs())
    }
}
#[derive(Default)]
struct Store {
    entries: VecDeque<Arc<Entry>>,
    epoch: u64,
    next_sequence: u64,
}
#[derive(Default)]
pub(super) struct Cache(Mutex<Store>);
pub(super) struct Lookup {
    sequence: u64,
    key: Key,
    request: Headers,
    epoch: u64,
    prior: Option<Arc<Entry>>,
    fresh: bool,
}

impl Cache {
    pub fn lookup(&self, r: &Request, headers: &Headers) -> Option<Lookup> {
        if r.method != "GET"
            || headers.iter().any(|(k, _)| {
                k.starts_with("if-") || matches!(k.as_str(), "authorization" | "range")
            })
        {
            return None;
        }
        let directives = Directives::parse(
            headers
                .iter()
                .filter(|(k, _)| k == "cache-control" || k == "pragma")
                .map(|(_, v)| v.as_str()),
        );
        if directives.no_store {
            return None;
        }
        let key = Key {
            url: r.url.to_string(),
            partition: r.partition(),
            cookie: values(headers, "cookie"),
        };
        let mut store = self.0.lock().unwrap_or_else(|e| e.into_inner());
        store.next_sequence = store.next_sequence.checked_add(1)?;
        let prior = store
            .entries
            .iter()
            .rev()
            .find(|e| e.matches(&key, headers))
            .cloned();
        let epoch = store.epoch;
        let sequence = store.next_sequence;
        drop(store);
        let fresh = prior.as_ref().is_some_and(|e| {
            !directives.no_cache && e.age() < e.lifetime.min(directives.max_age.unwrap_or(u64::MAX))
        });
        Some(Lookup {
            sequence,
            key,
            request: headers.clone(),
            epoch,
            prior,
            fresh,
        })
    }
    pub fn invalidate(&self, r: &Request, status: u16, headers: &HeaderMap) {
        if !(200..400).contains(&status) || matches!(r.method.as_str(), "GET" | "HEAD" | "OPTIONS")
        {
            return;
        }
        let mut targets = vec![r.url.to_string()];
        for key in ["location", "content-location"] {
            if let Ok(Some(raw)) = single(headers, key)
                && let Ok(mut u) = r.url.join(raw)
                && u.origin() == r.url.origin()
            {
                u.set_fragment(None);
                targets.push(u.to_string());
            }
        }
        let mut store = self.0.lock().unwrap_or_else(|e| e.into_inner());
        store.epoch = store.epoch.wrapping_add(1);
        store.entries.retain(|e| !targets.contains(&e.key.url));
    }
    pub fn commit(&self, l: Lookup, status: u16, h: &HeaderMap, body: &Bytes, received: Instant) {
        if status >= 500 {
            return;
        }
        // Prepare immutable metadata before taking the shared Profile lock.
        // A non-cacheable replacement must still evict its previous variant.
        let prepared = Self::prepare(&l, status, h, body);
        let mut store = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if l.epoch != store.epoch {
            return;
        }
        // Older readers may complete after a newer fill or revalidation.
        // They still return their own body but cannot replace the newer variant.
        if store
            .entries
            .iter()
            .any(|e| e.sequence > l.sequence && e.matches(&l.key, &l.request))
        {
            return;
        }
        store.entries.retain(|e| !e.matches(&l.key, &l.request));
        let Some(Prepared {
            vary,
            headers,
            age,
            lifetime,
            size,
        }) = prepared
        else {
            return;
        };
        let mut total = store.entries.iter().map(|e| e.size).sum::<usize>() + size;
        while store.entries.len() >= 256 || total > CAPACITY {
            if let Some(old) = store.entries.pop_front() {
                total -= old.size;
            }
        }
        store.entries.push_back(Arc::new(Entry {
            sequence: l.sequence,
            key: l.key,
            vary,
            headers,
            body: body.clone(),
            received,
            age,
            lifetime,
            size,
        }));
    }
    fn prepare(l: &Lookup, status: u16, h: &HeaderMap, body: &Bytes) -> Option<Prepared> {
        if status != 200
            || h.contains_key("set-cookie")
            || h.contains_key("content-range")
            || body.len() > CAPACITY
        {
            return None;
        }
        let cc = Directives::parse(
            h.get_all("cache-control")
                .iter()
                .map(|v| v.to_str().unwrap_or("no-store")),
        );
        if cc.no_store {
            return None;
        }
        let names = tokens(h, "vary").ok()?;
        if names.contains(&"*") || names.len() > 64 {
            return None;
        }
        let now = SystemTime::now();
        let server = date(h, "date").unwrap_or(now);
        let age = now
            .duration_since(server)
            .unwrap_or_default()
            .as_secs()
            .max(
                h.get("age")
                    .map_or(0, |v| v.to_str().ok().and_then(seconds).unwrap_or(u64::MAX)),
            );
        let lifetime = if cc.no_cache {
            0
        } else {
            cc.max_age.unwrap_or_else(|| {
                date(h, "expires")
                    .and_then(|t| t.duration_since(server).ok())
                    .unwrap_or_default()
                    .as_secs()
            })
        };
        if lifetime == 0 && !h.contains_key("etag") && !h.contains_key("last-modified") {
            return None;
        }
        let vary: Vec<_> = names
            .into_iter()
            .map(|name| {
                let k = name.to_ascii_lowercase();
                let v = values(&l.request, &k);
                (k, v)
            })
            .collect();
        let size = body.len()
            + l.key.url.len()
            + l.key.cookie.iter().map(String::len).sum::<usize>()
            + h.iter()
                .map(|(k, v)| k.as_str().len() + v.len())
                .sum::<usize>()
            + vary
                .iter()
                .map(|(k, v)| k.len() + v.iter().map(String::len).sum::<usize>())
                .sum::<usize>();
        if size > CAPACITY {
            return None;
        }
        Some(Prepared {
            vary,
            headers: h.clone(),
            age,
            lifetime,
            size,
        })
    }
}
impl Lookup {
    pub fn hit(&self) -> Option<(HeaderMap, Bytes)> {
        if !self.fresh {
            return None;
        }
        let e = self.prior.as_ref()?;
        let mut h = e.headers.clone();
        h.insert("age", e.age().into());
        Some((h, e.body.clone()))
    }
    pub fn conditional(&self, headers: &mut Headers) -> bool {
        if let Some(e) = &self.prior {
            for (src, dst) in [
                ("etag", "if-none-match"),
                ("last-modified", "if-modified-since"),
            ] {
                if let Some(v) = e.headers.get(src).and_then(|v| v.to_str().ok()) {
                    headers.push((dst.into(), v.to_owned()));
                    return true;
                }
            }
        }
        false
    }
    pub fn merge(&self, updates: &HeaderMap) -> Result<(HeaderMap, Bytes), ErrorCode> {
        let old = self.prior.as_ref().ok_or(ErrorCode::ProviderFailure)?;
        if let (Some(a), Some(b)) = (old.headers.get("etag"), updates.get("etag"))
            && a != b
        {
            return Err(ErrorCode::ProviderFailure);
        }
        let mut h = old.headers.clone();
        h.remove("age");
        h.remove("date");
        for k in updates.keys() {
            if matches!(
                k.as_str(),
                "content-length" | "content-encoding" | "transfer-encoding" | "connection"
            ) {
                continue;
            }
            h.remove(k);
            for value in updates.get_all(k) {
                h.append(k, value.clone());
            }
        }
        Ok((h, old.body.clone()))
    }
}
