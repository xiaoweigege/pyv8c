//! Fetch value types. Bytes are immutable snapshots; consuming an object only
//! disturbs its own body. No transport, V8 handles or JS callbacks live here.
pub mod headers;
use crate::{Object, binary::Blob};
pub use headers::{Guard, Headers, cursor, next, token};
use url::Url;

/// Diagnostic form: no credentials, query values, fragment, or embedded source.
pub fn diagnostic_url(input: &str) -> String {
    let Ok(mut url) = Url::parse(input) else {
        return "<invalid-url>".into();
    };
    if !matches!(url.scheme(), "http" | "https") {
        return format!("{}:<redacted>", url.scheme());
    }
    let _ = url.set_username("");
    let _ = url.set_password(None);
    let query = url.query().is_some();
    url.set_query(None);
    url.set_fragment(None);
    let mut text = url.to_string();
    if text.len() > 2048 {
        let mut end = 2048;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str("<truncated>");
    }
    if query {
        text.push_str("?<redacted>");
    }
    text
}

pub fn resolve(input: &str, base: Option<&str>) -> Result<Url, &'static str> {
    let base = base.and_then(|s| Url::parse(s).ok());
    Url::options()
        .base_url(base.as_ref())
        .parse(input)
        .map_err(|_| "Invalid URL")
}

pub fn method(value: &str) -> Result<String, &'static str> {
    if !token(value) {
        return Err("Invalid request method");
    }
    let upper = value.to_ascii_uppercase();
    match upper.as_str() {
        "CONNECT" | "TRACE" | "TRACK" => Err("Forbidden request method"),
        "GET" | "DELETE" | "HEAD" | "OPTIONS" | "POST" | "PUT" => Ok(upper),
        _ => Ok(value.to_owned()),
    }
}

pub fn blob(bytes: &[u8], mime: &str) -> Blob {
    Blob::from_bytes(bytes.to_vec(), mime)
}

#[derive(Clone)]
pub struct Request {
    pub url: String,
    pub method: String,
    pub headers: Headers,
    // Once exposed, the Headers wrapper becomes the sole owner of its list.
    // A transport or clone obtains an independent snapshot before submission.
    pub headers_id: Option<u64>,
    pub body: Option<Blob>,
    pub used: bool,
    pub signal: Option<u64>,
    pub mode: &'static str,
    pub credentials: &'static str,
    pub redirect: &'static str,
    pub cache: &'static str,
    pub referrer: String,
    pub referrer_policy: &'static str,
    pub integrity: String,
    pub keepalive: bool,
}
impl Request {
    pub fn new(url: String) -> Self {
        Self {
            url,
            method: "GET".into(),
            headers: Headers::new(Guard::Request),
            headers_id: None,
            body: None,
            used: false,
            signal: None,
            mode: "cors",
            credentials: "same-origin",
            redirect: "follow",
            cache: "default",
            referrer: "about:client".into(),
            referrer_policy: "",
            integrity: String::new(),
            keepalive: false,
        }
    }
    pub fn parse(input: &str, base: Option<&str>) -> Result<Self, &'static str> {
        let url = resolve(input, base)?;
        if !url.username().is_empty() || url.password().is_some() {
            return Err("Request URL contains credentials");
        }
        Ok(Self::new(url.into()))
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.body.is_some() && matches!(self.method.as_str(), "GET" | "HEAD") {
            return Err("GET or HEAD cannot have a request body");
        }
        if self.mode == "navigate" {
            return Err("Invalid request mode");
        }
        if self.mode == "no-cors" && !matches!(self.method.as_str(), "GET" | "POST" | "HEAD") {
            return Err("Invalid no-cors request method");
        }
        if self.cache == "only-if-cached" && self.mode != "same-origin" {
            return Err("only-if-cached requires same-origin mode");
        }
        Ok(())
    }
    pub fn object(self) -> Object {
        Object::new("Request", None, self)
    }
    pub fn object_mut(obj: &mut Object) -> Option<&mut Self> {
        obj.borrow("Request")
    }
    pub fn from_object(obj: &Object) -> Option<&Self> {
        obj.data.downcast_ref()
    }
}

#[derive(Clone)]
pub struct Response {
    pub url: String,
    pub status: u16,
    pub status_text: String,
    pub headers: Headers,
    pub headers_id: Option<u64>,
    pub body: Option<Blob>,
    pub used: bool,
    pub redirected: bool,
    pub kind: &'static str,
}
impl Response {
    pub fn new(status: u16, status_text: String, headers: Headers, body: Option<Blob>) -> Self {
        Self {
            url: String::new(),
            status,
            status_text,
            headers,
            headers_id: None,
            body,
            used: false,
            redirected: false,
            kind: "default",
        }
    }
    pub fn network(
        url: String,
        status: u16,
        status_text: String,
        headers: Vec<(String, String)>,
        body: Blob,
        redirected: bool,
        kind: &'static str,
    ) -> Self {
        let headers = Headers::network(headers);
        let body = (!matches!(status, 0 | 101 | 103 | 204 | 205 | 304)).then_some(body);
        let mut response = Self::new(status, status_text, headers, body);
        response.url = url;
        response.redirected = redirected;
        response.kind = kind;
        response
    }
    pub fn error() -> Object {
        let mut response = Self::new(0, String::new(), Headers::new(Guard::Immutable), None);
        response.kind = "error";
        response.object()
    }
    pub fn object(self) -> Object {
        Object::new("Response", None, self)
    }
    pub fn object_mut(obj: &mut Object) -> Option<&mut Self> {
        obj.borrow("Response")
    }
    pub fn from_object(obj: &Object) -> Option<&Self> {
        obj.data.downcast_ref()
    }
}
