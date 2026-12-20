use super::{Document, Result};
use crate::{
    dom::{Node, document::resolve_url},
    error::ErrorCode,
};

pub(super) enum Destination {
    Blank,
    Reset,
    Inline(Vec<u8>),
    Network(String, Vec<u8>),
    Failed,
}
#[derive(Debug, PartialEq)]
pub(crate) enum Origin {
    Opaque,
    Inherit(u64),
    Tuple(String, String, u16),
}

pub(super) fn resolve(raw: &str, base: &str) -> Option<String> {
    resolve_url(
        &raw.encode_utf16().collect::<Vec<_>>(),
        &base.encode_utf16().collect::<Vec<_>>(),
    )
    .ok()
    .map(Into::into)
}
pub(super) fn blocked(headers: &[(&str, &str)]) -> bool {
    headers.iter().any(|(name, value)| {
        name.eq_ignore_ascii_case("x-frame-options")
            || (name.eq_ignore_ascii_case("content-security-policy")
                && value.to_ascii_lowercase().contains("frame-ancestors"))
    })
}
pub(super) struct Policy {
    parent: u64,
    base: String,
    scripts: bool,
    opaque: bool,
}
impl Policy {
    pub fn root() -> Self {
        Self {
            parent: 0,
            base: String::new(),
            scripts: true,
            opaque: false,
        }
    }
    pub fn child(parent: u64, owner: &Document, element: &Node) -> Self {
        let sandbox = element
            .attrs
            .get("sandbox")
            .map(|v| String::from_utf16_lossy(v));
        let allows = |key: &str| {
            sandbox.as_ref().is_none_or(|tokens| {
                tokens
                    .split_ascii_whitespace()
                    .any(|t| t.eq_ignore_ascii_case(key))
            })
        };
        Self {
            parent,
            base: owner.base.clone(),
            scripts: owner.scripts && allows("allow-scripts"),
            opaque: owner.sandboxed_origin || !allows("allow-same-origin"),
        }
    }
    pub fn initial_origin(&self) -> Origin {
        if self.opaque || self.parent == 0 {
            Origin::Opaque
        } else {
            Origin::Inherit(self.parent)
        }
    }
    pub fn blank(self) -> Document {
        Document {
            url: "about:blank".into(),
            base: self.base,
            scripts: self.scripts,
            sandboxed_origin: self.opaque,
            body: vec![],
        }
    }
    pub fn apply(self, dest: Destination) -> Result<(Document, Origin)> {
        let mut origin = self.initial_origin();
        let mut doc = self.blank();
        match dest {
            Destination::Blank | Destination::Reset => {}
            Destination::Failed => origin = Origin::Opaque,
            Destination::Inline(body) => {
                doc.url = "about:srcdoc".into();
                doc.body = body;
            }
            Destination::Network(url, body) => {
                let address = resolve_url(&url.encode_utf16().collect::<Vec<_>>(), &[])
                    .map_err(|_| ErrorCode::InvalidArgument)?;
                origin = Origin::Tuple(
                    address.scheme().into(),
                    address.host_str().ok_or(ErrorCode::InvalidArgument)?.into(),
                    address
                        .port_or_known_default()
                        .ok_or(ErrorCode::InvalidArgument)?,
                );
                doc.url = url;
                doc.base = address.into();
                doc.body = body;
            }
        }
        if doc.sandboxed_origin {
            origin = Origin::Opaque;
        }
        Ok((doc, origin))
    }
}
