//! Parser discovery runs against Rust nodes, before their edges become observable.
use super::{Kind, Payload, Resource};
use crate::dom::{Dom, document::resolve_url};
use crate::error::ErrorCode;

pub(crate) struct Fetch {
    pub node: u64,
    pub url: String,
    pub base: String,
}

pub(super) fn resolve(raw: &[u16], base: &str) -> Option<String> {
    if raw.is_empty() {
        return None;
    }
    resolve_url(raw, &base.encode_utf16().collect::<Vec<_>>())
        .ok()
        .map(Into::into)
}

pub(super) fn classic(element: &crate::dom::Node) -> bool {
    !element.attrs.contains_key("nomodule")
        && element.attrs.get("type").is_none_or(|raw| {
            matches!(
                String::from_utf16_lossy(raw)
                    .trim()
                    .to_ascii_lowercase()
                    .as_str(),
                "" | "text/javascript"
                    | "application/javascript"
                    | "text/ecmascript"
                    | "application/ecmascript"
            )
        })
}

pub(super) fn discover(
    dom: &mut Dom,
    nodes: Vec<u64>,
    base: &mut String,
    scripts: bool,
) -> Result<(Vec<Resource>, Vec<Fetch>), ErrorCode> {
    let mut resources = Vec::new();
    let mut requests = Vec::new();
    let mut saw_base = false;
    for node in nodes {
        let element = dom.node(node).map_err(|_| ErrorCode::UnknownObject)?;
        let attrs = &element.attrs;
        let field = |key: &str| {
            attrs
                .get(key)
                .map(|v| String::from_utf16_lossy(v).to_ascii_lowercase())
                .unwrap_or_default()
        };
        let src = attrs.get("src");
        let (kind, url) = match element.name.as_str() {
            "base" if !saw_base => {
                if let Some(href) = attrs.get("href") {
                    saw_base = true;
                    if let Some(url) = resolve(href, base) {
                        *base = url;
                    }
                }
                continue;
            }
            "iframe" => (Kind::Frame, None),
            "script" if scripts && classic(element) => {
                let kind = if src.is_some() && attrs.contains_key("async") {
                    Kind::Async
                } else if src.is_some() && attrs.contains_key("defer") {
                    Kind::Deferred
                } else {
                    Kind::Blocking
                };
                (kind, src)
            }
            "img" if src.is_some() => (Kind::Image, src),
            "link" if attrs.contains_key("href") && field("rel") == "stylesheet" => {
                (Kind::Style, attrs.get("href"))
            }
            _ => continue,
        };
        let payload = match url {
            None => Payload::Local,
            Some(raw) => match resolve(raw, base) {
                Some(url) => {
                    requests.push(Fetch {
                        node,
                        url,
                        base: base.clone(),
                    });
                    Payload::Pending
                }
                None => Payload::Failed,
            },
        };
        if element.name == "script" && (src.is_some() || !element.children.is_empty()) {
            dom.mark_script_started(node)
                .map_err(|_| ErrorCode::UnknownObject)?;
        }
        resources.push(Resource {
            node,
            kind,
            payload,
        });
    }
    Ok((resources, requests))
}
