//! Live node state for the parsed document. No JS wrappers or engine calls here.
use crate::document::{Node, Snapshot};

pub enum ResultValue {
    Null,
    Undefined,
    Node(u32),
    Text(String),
    Number(f64),
    Bool(bool),
}
use ResultValue::*;

pub fn supports(interface: &str, key: &str, write: bool) -> bool {
    if write {
        return matches!(
            (interface, key),
            ("Document", "title") | ("Node", "textContent") | ("Element", "id" | "className")
        );
    }
    matches!(
        (interface, key),
        (
            "Document",
            "title"
                | "readyState"
                | "URL"
                | "documentURI"
                | "cookie"
                | "body"
                | "head"
                | "documentElement"
                | "getElementById"
        ) | (
            "Node",
            "textContent"
                | "parentNode"
                | "parentElement"
                | "nodeName"
                | "nodeType"
                | "ownerDocument"
                | "firstChild"
                | "lastChild"
        ) | (
            "Element",
            "id" | "className"
                | "tagName"
                | "localName"
                | "getAttribute"
                | "setAttribute"
                | "hasAttribute"
        )
    )
}

pub struct Tree {
    pub snapshot: Snapshot,
    pub ready: usize,
}
impl Tree {
    pub fn brand(&self, id: u32) -> &'static str {
        let node = &self.snapshot.nodes[id as usize];
        match node.kind {
            9 => "HTMLDocument",
            3 => "Text",
            8 => "Comment",
            10 => "DocumentType",
            _ => match node.name.as_str() {
                "html" => "HTMLHtmlElement",
                "body" => "HTMLBodyElement",
                "head" => "HTMLHeadElement",
                "title" => "HTMLTitleElement",
                "script" => "HTMLScriptElement",
                "div" => "HTMLDivElement",
                "span" => "HTMLSpanElement",
                "p" => "HTMLParagraphElement",
                "a" => "HTMLAnchorElement",
                "input" => "HTMLInputElement",
                "button" => "HTMLButtonElement",
                "img" => "HTMLImageElement",
                _ => "HTMLElement",
            },
        }
    }
    fn append(&mut self, parent: u32, kind: u16, name: &str, text: &str) -> u32 {
        let id = self.snapshot.nodes.len() as u32;
        self.snapshot.nodes.push(Node {
            kind,
            name: name.into(),
            text: text.into(),
            parent: Some(parent),
            ..Default::default()
        });
        self.snapshot.nodes[parent as usize].children.push(id);
        id
    }
    fn replace_text(&mut self, id: u32, text: &str) {
        let node = &mut self.snapshot.nodes[id as usize];
        match node.kind {
            3 | 8 => node.text = text.to_string(),
            1 => {
                node.text.clear();
                for child in std::mem::take(&mut node.children) {
                    self.snapshot.nodes[child as usize].parent = None;
                }
                if !text.is_empty() {
                    self.append(id, 3, "#text", text);
                }
            }
            _ => (),
        }
    }
    pub fn invoke(
        &mut self,
        id: u32,
        key: &str,
        write: bool,
        args: &[String],
    ) -> Option<ResultValue> {
        let node = self.snapshot.nodes.get_mut(id as usize)?;
        let attr = match key {
            "className" => "class",
            _ => key,
        };
        if write || key == "setAttribute" {
            match key {
                "title" => {
                    let title = self
                        .snapshot
                        .title_element()
                        .unwrap_or_else(|| self.append(self.snapshot.head, 1, "title", ""));
                    self.replace_text(title, &args[0]);
                }
                "textContent" => self.replace_text(id, &args[0]),
                _ => {
                    let (name, value) = if key == "setAttribute" {
                        (args[0].to_ascii_lowercase(), &args[1])
                    } else {
                        (attr.to_string(), &args[0])
                    };
                    if let Some((_, old)) = node.attrs.iter_mut().find(|(k, _)| k == &name) {
                        old.clone_from(value)
                    } else {
                        node.attrs.push((name, value.clone()))
                    }
                }
            }
            return Some(Undefined);
        }
        Some(match key {
            "title" => Text(self.snapshot.title()),
            "URL" | "documentURI" => Text(self.snapshot.url.clone()),
            "cookie" => Text(self.snapshot.cookie.clone()),
            "readyState" => Text(["loading", "interactive", "complete"][self.ready].into()),
            "body" => ResultValue::Node(self.snapshot.body),
            "head" => ResultValue::Node(self.snapshot.head),
            "documentElement" => ResultValue::Node(self.snapshot.html),
            "getElementById" => self
                .snapshot
                .get_element_by_id(&args[0])
                .map_or(Null, ResultValue::Node),
            "textContent" if matches!(node.kind, 9 | 10) => Null,
            "textContent" => Text(self.snapshot.text_content(id)),
            "nodeType" => Number(node.kind.into()),
            "nodeName" | "tagName" if node.kind == 1 => Text(node.name.to_ascii_uppercase()),
            "nodeName" | "localName" => Text(node.name.clone()),
            "parentNode" => node.parent.map_or(Null, ResultValue::Node),
            "parentElement" => node
                .parent
                .filter(|p| *p != 0)
                .map_or(Null, ResultValue::Node),
            "ownerDocument" if id == 0 => Null,
            "ownerDocument" => ResultValue::Node(0),
            "firstChild" => node
                .children
                .first()
                .copied()
                .map_or(Null, ResultValue::Node),
            "lastChild" => node
                .children
                .last()
                .copied()
                .map_or(Null, ResultValue::Node),
            "id" | "className" => Text(node.attr(attr).unwrap_or_default().into()),
            "getAttribute" => node.attr(&args[0]).map_or(Null, |v| Text(v.into())),
            "hasAttribute" => Bool(node.attr(&args[0]).is_some()),
            _ => return None,
        })
    }
}
