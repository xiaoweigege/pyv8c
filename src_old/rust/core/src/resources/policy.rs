#[cfg(test)]
mod tests;
// Per-hop authorization is reset on every redirect.
use super::{
    ResourceRequest,
    cookies::{Jar, same_site},
};
use crate::error::ErrorCode::{self, InvalidArgument, NotSupported, ProviderFailure};
use url::Url;
use wreq::header::HeaderMap;

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Redirect {
    #[default]
    Manual,
    Follow,
    Error,
}
#[derive(Clone, Copy, Default, PartialEq)]
pub enum Credentials {
    #[default]
    Explicit,
    Include,
    SameOrigin,
    Omit,
}
#[derive(Clone, Copy, Default, PartialEq)]
pub enum Mode {
    #[default]
    Transport,
    SameOrigin,
    Cors,
}
#[derive(Clone, Default)]
pub struct Options {
    pub hook: Option<super::hook::Hook>,
    pub initiator: String,
    pub redirect: Redirect,
    pub credentials: Credentials,
    pub mode: Mode,
}

impl ResourceRequest {
    pub(crate) fn page(
        url: String,
        initiator: String,
        fetch: Option<Credentials>,
    ) -> Result<Self, ErrorCode> {
        if url.is_empty() || url.contains(['\r', '\n', '\0']) {
            return Err(InvalidArgument);
        }
        let (credentials, mode) = match fetch {
            Some(c) => (c, Mode::Cors),
            None => (Credentials::Include, Mode::Transport),
        };
        Ok(Self {
            url,
            method: "GET".into(),
            headers: vec![],
            body: vec![],
            policy: Options {
                initiator,
                credentials,
                mode,
                redirect: Redirect::Follow,
                hook: None,
            },
        })
    }
}

pub(super) struct Request {
    pub url: Url,
    pub method: String,
    pub body: bytes::Bytes,
    socket: bool,
    headers: Vec<(String, String)>,
    options: Options,
    source: Url,
    jar: Jar,
    hops: u8,
    cross_site: bool,
    tainted: bool,
    preflight_ok: bool,
}

fn validate(url: &Url) -> Result<(), ErrorCode> {
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(InvalidArgument);
    }
    Ok(())
}

impl Request {
    pub fn new(raw: ResourceRequest, jar: Jar, socket: bool) -> Result<Self, ErrorCode> {
        let options = raw.policy;
        let mut url = match Url::parse(&raw.url) {
            Ok(url) => url,
            Err(_) => Url::parse(&options.initiator)
                .and_then(|base| base.join(&raw.url))
                .map_err(|_| InvalidArgument)?,
        };
        if socket {
            if url.fragment().is_some() || options.mode == Mode::Cors {
                return Err(InvalidArgument);
            }
            let scheme = match url.scheme() {
                "ws" => "http",
                "wss" => "https",
                _ => return Err(InvalidArgument),
            };
            url.set_scheme(scheme).map_err(|_| InvalidArgument)?;
        }
        validate(&url)?;
        url.set_fragment(None);
        let source = if options.initiator.is_empty() {
            if options.mode != Mode::Transport || options.credentials == Credentials::SameOrigin {
                return Err(InvalidArgument);
            }
            url.clone()
        } else {
            let s = Url::parse(&options.initiator).map_err(|_| InvalidArgument)?;
            validate(&s)?;
            s
        };
        let upper = raw.method.to_ascii_uppercase();
        let method = match upper.as_str() {
            "CONNECT" | "TRACE" | "TRACK" => return Err(InvalidArgument),
            "GET" | "POST" | "PUT" | "HEAD" | "DELETE" | "OPTIONS" => upper,
            _ => raw.method,
        };
        if (socket && method != "GET")
            || (matches!(method.as_str(), "GET" | "HEAD") && !raw.body.is_empty())
        {
            return Err(InvalidArgument);
        }
        let mut headers = Vec::new();
        for (key, value) in raw.headers {
            let key = key.to_ascii_lowercase();
            match key.as_str() {
                "host"
                | "connection"
                | "upgrade"
                | "transfer-encoding"
                | "content-length"
                | "proxy-authorization"
                | "te"
                | "trailer"
                | "keep-alive" => return Err(InvalidArgument),
                "cookie" if options.credentials != Credentials::Explicit => {
                    return Err(InvalidArgument);
                }
                "origin"
                    if !options.initiator.is_empty()
                        || options.credentials != Credentials::Explicit =>
                {
                    return Err(InvalidArgument);
                }
                _ => {}
            }
            if options.mode == Mode::Cors
                && (key.starts_with("access-control-request-") || key == "cookie")
            {
                return Err(InvalidArgument);
            }
            if options.mode == Mode::Cors && headers.iter().any(|(k, _)| k == &key) {
                return Err(NotSupported);
            }
            headers.push((key, value.trim_matches([' ', '\t']).to_owned()));
        }
        let cross_site = !same_site(&source, &url);
        Ok(Self {
            url,
            method,
            body: raw.body.into(),
            headers,
            socket,
            source,
            jar,
            options,
            hops: 0,
            tainted: false,
            preflight_ok: false,
            cross_site,
        })
    }
    fn cross(&self) -> bool {
        self.tainted || self.source.origin() != self.url.origin()
    }
    fn credentials(&self) -> bool {
        self.options.credentials == Credentials::Include
            || (self.options.credentials == Credentials::SameOrigin && !self.cross())
    }
    pub(super) fn origin(&self) -> String {
        if self.tainted {
            "null".into()
        } else {
            self.source.origin().ascii_serialization()
        }
    }
    pub fn headers(&self) -> Result<Vec<(String, String)>, ErrorCode> {
        let mut out = self.headers.clone();
        if self.cross() && self.options.mode == Mode::SameOrigin {
            return Err(ProviderFailure);
        }
        if !self.preflight_ok && self.preflight().is_some() {
            return Err(NotSupported);
        }
        if !self.options.initiator.is_empty()
            && (self.socket
                || (self.options.mode == Mode::Cors && self.cross())
                || !matches!(self.method.as_str(), "GET" | "HEAD"))
        {
            out.push(("origin".into(), self.origin()));
        }
        if self.credentials()
            && let Some(value) = self.jar.header(&self.url, !self.cross_site)
        {
            out.push(("cookie".into(), value));
        }
        Ok(out)
    }
    pub(super) fn partition(&self) -> (String, String, Mode, Credentials) {
        (
            self.source.origin().ascii_serialization(),
            self.origin(),
            self.options.mode,
            self.options.credentials,
        )
    }
    pub(super) fn preflight(&self) -> Option<super::preflight::Key> {
        if self.options.mode != Mode::Cors || !self.cross() {
            return None;
        }
        let mut names: Vec<_> = self
            .headers
            .iter()
            .filter(|(k, v)| !simple(k, v))
            .map(|(k, _)| k.clone())
            .collect();
        if names.is_empty() && matches!(self.method.as_str(), "GET" | "HEAD" | "POST") {
            return None;
        }
        names.sort_unstable();
        Some(super::preflight::Key {
            partition: self.partition(),
            url: self.url.to_string(),
            method: self.method.clone(),
            names,
        })
    }
    pub(super) fn authorize(&mut self) {
        self.preflight_ok = true;
    }
    pub(super) fn check_cors(&self, headers: &HeaderMap) -> Result<(), ErrorCode> {
        if self.options.mode == Mode::Cors && self.cross() {
            let credentialed = self.options.credentials == Credentials::Include;
            let allowed = single(headers, "access-control-allow-origin")?.ok_or(ProviderFailure)?;
            if !(allowed == self.origin() || allowed == "*" && !credentialed)
                || credentialed
                    && single(headers, "access-control-allow-credentials")? != Some("true")
            {
                return Err(ProviderFailure);
            }
        }
        Ok(())
    }
    pub fn accept(&self, headers: &HeaderMap) -> Result<(), ErrorCode> {
        self.check_cors(headers)?;
        if self.credentials() {
            for value in headers.get_all("set-cookie").iter() {
                if let Ok(line) = value.to_str() {
                    self.jar.store(&self.url, !self.cross_site, line);
                }
            }
        }
        Ok(())
    }
    pub fn redirect(&mut self, status: u16, headers: &HeaderMap) -> Result<bool, ErrorCode> {
        if !matches!(status, 301 | 302 | 303 | 307 | 308)
            || self.options.redirect == Redirect::Manual
        {
            return Ok(false);
        }
        if self.options.redirect == Redirect::Error {
            return Err(ProviderFailure);
        }
        let Some(location) = single(headers, "location")? else {
            return Ok(false);
        };
        if self.hops >= 20 {
            return Err(ProviderFailure);
        }
        let mut next = self.url.join(location).map_err(|_| ProviderFailure)?;
        validate(&next).map_err(|_| ProviderFailure)?;
        next.set_fragment(None);
        if (matches!(status, 301 | 302) && self.method == "POST")
            || (status == 303 && !matches!(self.method.as_str(), "GET" | "HEAD"))
        {
            self.method = "GET".into();
            self.body.clear();
            self.headers.retain(|(k, _)| {
                !matches!(
                    k.as_str(),
                    "content-type" | "content-encoding" | "content-language" | "content-location"
                )
            });
        }
        if self.url.origin() != next.origin() {
            self.tainted |= self.cross();
            self.headers.retain(|(k, _)| {
                !matches!(
                    k.as_str(),
                    "authorization" | "cookie" | "origin" | "referer"
                )
            });
        }
        self.cross_site |= !same_site(&self.source, &next);
        self.url = next;
        self.preflight_ok = false;
        self.hops += 1;
        Ok(true)
    }
}

pub(super) fn single<'a>(headers: &'a HeaderMap, key: &str) -> Result<Option<&'a str>, ErrorCode> {
    let mut values = headers.get_all(key).iter();
    let value = values
        .next()
        .map(|v| v.to_str())
        .transpose()
        .map_err(|_| ProviderFailure)?;
    if values.next().is_some() {
        return Err(ProviderFailure);
    }
    Ok(value)
}
fn simple(key: &str, value: &str) -> bool {
    if value.len() > 128 {
        return false;
    }
    match key {
        "range" => {
            let Some((start, end)) = value.strip_prefix("bytes=").and_then(|v| v.split_once('-'))
            else {
                return false;
            };
            start.bytes().all(|b| b.is_ascii_digit())
                && end.bytes().all(|b| b.is_ascii_digit())
                && start
                    .parse::<u64>()
                    .is_ok_and(|a| end.is_empty() || end.parse::<u64>().is_ok_and(|b| b >= a))
        }
        "accept-language" | "content-language" => value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" *,-.;=".contains(&b)),
        "accept" | "content-type" => {
            !value
                .bytes()
                .any(|b| b.is_ascii_control() || b"\"():<>?@[\\]{}".contains(&b))
                && (key == "accept"
                    || matches!(
                        value
                            .split(';')
                            .next()
                            .unwrap_or_default()
                            .trim()
                            .to_ascii_lowercase()
                            .as_str(),
                        "text/plain" | "application/x-www-form-urlencoded" | "multipart/form-data"
                    ))
        }
        _ => false,
    }
}
