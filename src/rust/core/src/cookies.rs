//! Profile-local, memory-only subresource cookies. Never hold a lock across I/O.
use cookie::SameSite;
use cookie_store::{Cookie, CookieDomain};
use std::sync::Mutex;
use url::Url;

/// The transport alone may update cookies. Engine sessions borrow a read-only
/// view of this jar; neither the HTTP client nor transport callbacks escape.
#[derive(Default)]
pub struct CookieJar(Mutex<Vec<Cookie<'static>>>);

pub(super) fn same_site(a: &Url, b: &Url) -> bool {
    let site = |url: &Url| {
        let host = url.host_str().unwrap_or_default();
        psl::domain_str(host).unwrap_or(host).to_owned()
    };
    a.scheme() == b.scheme() && site(a) == site(b)
}

impl CookieJar {
    pub fn script_value(&self, url: &str) -> String {
        Url::parse(url)
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https"))
            .and_then(|url| self.header(&url, true, true))
            .unwrap_or_default()
    }

    pub(super) fn header(&self, url: &Url, local: bool, script_access: bool) -> Option<String> {
        let jar = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let mut selected: Vec<_> = jar
            .iter()
            .filter(|c| {
                !c.is_expired()
                    && (!script_access || c.http_only() != Some(true))
                    && c.matches(url)
                    && (url.scheme() == "https" || c.secure() != Some(true))
                    && (local || c.same_site() == Some(SameSite::None))
            })
            .collect();
        selected.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
        let count = selected.len();
        if selected.is_empty() {
            drop(jar);
            tracing::trace!(target: "pyv8c.cookie", count, script_access, local, "cookie.selected");
            return None;
        }
        let mut header = String::new();
        for c in selected {
            if !header.is_empty() {
                header.push_str("; ");
            }
            header.push_str(c.name());
            header.push('=');
            header.push_str(c.value());
        }
        drop(jar);
        tracing::trace!(target: "pyv8c.cookie", count, script_access, local, "cookie.selected");
        Some(header)
    }
    pub(super) fn store(&self, url: &Url, local: bool, line: &str) {
        let reject = |reason: &'static str| {
            tracing::trace!(target: "pyv8c.cookie", reason, "cookie.rejected");
        };
        if line.len() > 4096 {
            reject("size_limit");
            return;
        }
        if line
            .split(';')
            .skip(1)
            .any(|v| v.trim().eq_ignore_ascii_case("partitioned"))
        {
            reject("partitioned_not_supported");
            return;
        }
        let Ok(c) = Cookie::parse(line, url) else {
            reject("invalid_cookie");
            return;
        };
        let secure = c.secure() == Some(true);
        let none = c.same_site() == Some(SameSite::None);
        let name = c.name().to_ascii_lowercase();
        if http::HeaderName::from_bytes(c.name().as_bytes()).is_err()
            || (secure && url.scheme() != "https")
            || (!local && !none)
            || (!secure && (none || name.starts_with("__secure-") || name.starts_with("__host-")))
            || (name.starts_with("__host-") && (c.domain().is_some() || c.path() != Some("/")))
            || matches!(&c.domain,CookieDomain::Suffix(d) if psl::domain_str(d).is_none() || d.parse::<std::net::IpAddr>().is_ok())
        {
            reject("cookie_policy");
            return;
        }
        // Metadata only; snapshot before moving the cookie, publish after unlocking.
        let metadata =
            tracing::enabled!(target: "pyv8c.cookie", tracing::Level::DEBUG).then(|| {
                (
                    c.name().to_owned(),
                    c.value().to_owned(),
                    c.domain.as_cow().map(|value| value.into_owned()),
                    c.path.to_string(),
                    c.http_only() == Some(true),
                    format!("{:?}", c.same_site()),
                )
            });
        let mut jar = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let before = jar.len();
        jar.retain(|v| !v.is_expired());
        let expired = before - jar.len();
        let mut evicted = false;
        let action = if url.scheme() != "https"
            && jar
                .iter()
                .any(|v| v.secure() == Some(true) && v.name() == c.name() && v.domain.matches(url))
        {
            "rejected_secure_overwrite"
        } else if let Some(i) = jar.iter().position(|v| {
            v.name() == c.name() && v.domain.as_cow() == c.domain.as_cow() && *v.path == *c.path
        }) {
            if c.is_expired() {
                jar.remove(i);
                "delete"
            } else {
                jar[i] = c.into_owned();
                "replace"
            }
        } else if !c.is_expired() {
            if jar.len() == 3000 {
                jar.remove(0);
                evicted = true;
            }
            jar.push(c.into_owned());
            "insert"
        } else {
            "expired_noop"
        };
        drop(jar);
        if let Some((name, value, domain, path, http_only, same_site)) = metadata {
            tracing::debug!(target: "pyv8c.cookie", action, name, value, domain, path, secure, http_only, same_site, expired, evicted, "cookie.store.result");
        }
    }
}
