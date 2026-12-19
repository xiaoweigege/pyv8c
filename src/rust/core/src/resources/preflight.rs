//! Profile-local CORS permissions. Exact grants cannot authorize a different hop.
use super::policy::{Credentials, Mode, Request, single};
use crate::error::ErrorCode::{self, ProviderFailure};
use http::HeaderMap;
use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant},
};

pub(super) type Partition = (String, String, Mode, Credentials);
#[derive(PartialEq)]
pub(super) struct Key {
    pub partition: Partition,
    pub url: String,
    pub method: String,
    pub names: Vec<String>,
}
impl Key {
    pub fn headers(&self) -> Vec<(String, String)> {
        let mut headers = vec![
            ("origin".into(), self.partition.1.clone()),
            ("access-control-request-method".into(), self.method.clone()),
        ];
        if !self.names.is_empty() {
            headers.push((
                "access-control-request-headers".into(),
                self.names.join(","),
            ));
        }
        headers
    }
    pub fn validate(
        &self,
        req: &Request,
        status: u16,
        headers: &HeaderMap,
    ) -> Result<Duration, ErrorCode> {
        if !(200..300).contains(&status) {
            return Err(ProviderFailure);
        }
        req.check_cors(headers)?;
        let wildcard = self.partition.3 != Credentials::Include;
        let methods = tokens(headers, "access-control-allow-methods")?;
        if !matches!(self.method.as_str(), "GET" | "HEAD" | "POST")
            && !(methods.contains(&self.method.as_str()) || wildcard && methods.contains(&"*"))
        {
            return Err(ProviderFailure);
        }
        let allowed = tokens(headers, "access-control-allow-headers")?;
        for name in &self.names {
            if !(allowed.iter().any(|s| s.eq_ignore_ascii_case(name))
                || wildcard && name != "authorization" && allowed.contains(&"*"))
            {
                return Err(ProviderFailure);
            }
        }
        let seconds =
            single(headers, "access-control-max-age")?.map_or(5, |s| s.parse::<u64>().unwrap_or(0));
        Ok(Duration::from_secs(seconds.min(7200)))
    }
}
pub(super) fn tokens<'a>(headers: &'a HeaderMap, key: &str) -> Result<Vec<&'a str>, ErrorCode> {
    let mut values = vec![];
    for value in headers.get_all(key) {
        for token in value
            .to_str()
            .map_err(|_| ProviderFailure)?
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if !super::token(token) {
                return Err(ProviderFailure);
            }
            values.push(token);
        }
    }
    Ok(values)
}
#[derive(Default)]
pub(super) struct Permissions(Mutex<VecDeque<(Key, Instant)>>);
impl Permissions {
    pub fn allows(&self, key: &Key) -> bool {
        let now = Instant::now();
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|(k, until)| k == key && *until > now)
    }
    pub fn remember(&self, key: Key, ttl: Duration) {
        let now = Instant::now();
        let mut grants = self.0.lock().unwrap_or_else(|e| e.into_inner());
        grants.retain(|(k, until)| k != &key && *until > now);
        if !ttl.is_zero() {
            if grants.len() >= 256 {
                grants.pop_front();
            }
            grants.push_back((key, now + ttl));
        }
    }
}
