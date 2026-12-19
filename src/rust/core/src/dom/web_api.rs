//! Synchronous Web IDL operations. Only the trusted linker supplies operation IDs.
use super::{
    Dom, Result,
    command::{Command, Effects},
};

use crate::WebOperation;
use crate::WebResult as Value;

impl Dom {
    fn element_id(&self, id: u64) -> u64 {
        self.nodes
            .get(&id)
            .filter(|n| n.kind == 1)
            .map_or(0, |_| id)
    }

    fn equal_tree(&self, left: u64, right: u64) -> Result<bool> {
        let mut stack = vec![(left, right)];
        while let Some((a, b)) = stack.pop() {
            let (a, b) = (self.node(a)?, self.node(b)?);
            if a.kind != b.kind
                || a.name != b.name
                || a.attrs != b.attrs
                || a.text != b.text
                || a.children.len() != b.children.len()
            {
                return Ok(false);
            }
            stack.extend(a.children.iter().copied().zip(b.children.iter().copied()));
        }
        Ok(true)
    }

    fn compare_position(&self, left: u64, right: u64) -> Result<u64> {
        const PRECEDING: u64 = 2;
        const FOLLOWING: u64 = 4;
        const CONTAINS: u64 = 8;
        const CONTAINED_BY: u64 = 16;
        let path = |mut id| -> Result<Vec<u64>> {
            let mut ids = Vec::new();
            while id != 0 {
                ids.push(id);
                id = self.node(id)?.parent;
            }
            Ok(ids)
        };
        self.node(right)?;
        let (mut a, mut b) = (path(left)?, path(right)?);
        if a.last() != b.last() {
            // Disconnected trees: stable implementation-specific order by root ID.
            return Ok(1
                | 32
                | if a.last() < b.last() {
                    FOLLOWING
                } else {
                    PRECEDING
                });
        }
        while !a.is_empty() && a.last() == b.last() {
            a.pop();
            b.pop();
        }
        Ok(match (a.last(), b.last()) {
            (None, None) => 0,
            (None, _) => FOLLOWING | CONTAINED_BY,
            (_, None) => PRECEDING | CONTAINS,
            (Some(x), Some(y)) => {
                if self.nodes[x].index < self.nodes[y].index {
                    FOLLOWING
                } else {
                    PRECEDING
                }
            }
        })
    }

    pub(crate) fn web_api(
        &mut self,
        target: u64,
        op: WebOperation<'_>,
        effects: &mut Effects,
    ) -> Result<Value> {
        use WebOperation::*;
        let receiver = self.node(target);
        let result = match op {
            DocumentTitle => {
                let title = self.query(target, &[116, 105, 116, 108, 101], false)?;
                let raw = if title == 0 {
                    vec![]
                } else {
                    self.text_content(title)?
                };
                Value::String(super::tokens::collapse(&raw))
            }
            SetDocumentTitle(value) => {
                self.set_title(target, value)?;
                Value::Undefined
            }
            ClassList => return self.same_object(target, super::objects::View::ClassList),
            SetClassList(value) => {
                self.set_attr(target, super::tokens::CLASS, Some(value))?;
                Value::Undefined
            }
            TokenLength | TokenItem(_) | TokenString | TokenValue | SetTokenValue(_)
            | TokenAdd(_) | TokenRemove(_) | TokenReplace(..) | TokenContains(_)
            | TokenToggle(..) => return self.tokens(target, op),
            Implementation => {
                return self.same_object(target, super::objects::View::Implementation);
            }
            CreateHTMLDocument(title) => {
                let doc = self.document(self.implementation_realm(target)?, false);
                if let Some(title) = title {
                    self.set_title(doc, title)?;
                }
                Value::Node(doc)
            }
            CreateElement(tag) => Value::Node(self.element(target, tag)?),
            QuerySelector(selector) => Value::node(self.query(target, selector, false)?),
            GetAttribute(key) => self.attr(target, key)?.map_or(Value::Null, Value::String),
            HasAttribute(key) => Value::Boolean(self.attr(target, key)?.is_some()),
            SetAttribute(..) | RemoveAttribute(_) | AppendChild(_) | RemoveChild(_)
            | AdoptNode(_) | Remove => {
                use super::command::DomOperation as P;
                let (op, related, first, second): (_, _, &[u16], &[u16]) = match op {
                    SetAttribute(key, val) => (P::SetAttribute, 0, key, val),
                    RemoveAttribute(key) => (P::RemoveAttribute, 0, key, &[]),
                    AppendChild(node) => (P::AppendChild, node, &[], &[]),
                    RemoveChild(node) => (P::RemoveChild, node, &[], &[]),
                    AdoptNode(node) => (P::AdoptNode, node, &[], &[]),
                    Remove => (P::DetachNode, 0, &[], &[]),
                    _ => unreachable!(),
                };
                *effects = self
                    .run_dom(Command {
                        op,
                        related,
                        first,
                        second,
                        target,
                        number: 0,
                    })?
                    .effects;
                if related != 0 {
                    Value::Node(related)
                } else {
                    Value::Undefined
                }
            }
            CollectionLength | CollectionItem(_) | NamedItem(_) => {
                return self.collection_call(target, op);
            }
            ChildNodes | Children => return self.live_children(target, matches!(op, Children)),
            GetAttributeNames => Value::Array(
                receiver?
                    .attrs
                    .keys()
                    .map(|name| Value::String(name.encode_utf16().collect()))
                    .collect(),
            ),
            ParentElement => Value::node(self.element_id(receiver?.parent)),
            FirstElementChild | LastElementChild | ChildElementCount => {
                let mut elements = receiver?
                    .children
                    .iter()
                    .copied()
                    .filter(|id| self.nodes[id].kind == 1);
                match op {
                    ChildElementCount => Value::Integer(elements.count() as i32),
                    FirstElementChild => Value::node(elements.next().unwrap_or(0)),
                    _ => Value::node(elements.next_back().unwrap_or(0)),
                }
            }
            PreviousElementSibling | NextElementSibling => {
                if receiver?.parent != 0 {
                    let siblings = &self.node(receiver?.parent)?.children;
                    let element = |id: &&u64| self.nodes[id].kind == 1;
                    let found = if matches!(op, PreviousElementSibling) {
                        siblings[..receiver?.index].iter().rev().find(element)
                    } else {
                        siblings[receiver?.index + 1..].iter().find(element)
                    };
                    Value::node(found.copied().unwrap_or(0))
                } else {
                    Value::Null
                }
            }
            CreateTextNode(text) => {
                if receiver?.kind != 9 {
                    return Err(super::HIERARCHY);
                }
                let id = self.allocate(3, receiver?.realm, target, "#text");
                self.nodes.get_mut(&id).unwrap().text = text.to_vec();
                Value::Node(id)
            }
            SubstringData(offset, count) => {
                if receiver?.kind != 3 {
                    return Err(crate::error::ErrorCode::InvalidArgument as i32);
                }
                let tail = receiver?
                    .text
                    .get(offset as usize..)
                    .ok_or(super::INDEX_SIZE)?;
                Value::String(tail[..tail.len().min(count as usize)].to_vec())
            }
            CompareDocumentPosition(other) => {
                Value::Integer(self.compare_position(target, other)? as i32)
            }
            IsEqualNode(other) => Value::Boolean(match other {
                Some(id) => self.equal_tree(target, id)?,
                None => false,
            }),
            HasAttributes => Value::Boolean(!receiver?.attrs.is_empty()),
            ToggleAttribute(key, force) => {
                let name = super::checked_name(key)?.to_ascii_lowercase();
                let present = receiver?.attrs.contains_key(&name);
                let wanted = force.unwrap_or(!present);
                if present != wanted {
                    use super::command::DomOperation::{RemoveAttribute, SetAttribute};
                    *effects = self
                        .run_dom(Command {
                            op: if wanted {
                                SetAttribute
                            } else {
                                RemoveAttribute
                            },
                            second: &[],
                            target,
                            first: key,
                            number: 0,
                            related: 0,
                        })?
                        .effects;
                }
                Value::Boolean(wanted)
            }
            Contains(other) => Value::Boolean(if let Some(other) = other {
                self.node(other)?;
                self.within(other, target)
            } else {
                false
            }),
            HasChildNodes => Value::Boolean(!receiver?.children.is_empty()),
            IsSameNode(other) => Value::Boolean(other == Some(target)),
            GetRootNode(_composed) => {
                let mut root = target;
                loop {
                    let parent = self.node(root)?.parent;
                    if parent == 0 {
                        break;
                    }
                    root = parent;
                }
                Value::Node(root)
            }
            GetElementById(key) => Value::node(self.query(target, key, true)?),
            DocumentDir | SetDocumentDir(_) => {
                let root = receiver?
                    .children
                    .iter()
                    .copied()
                    .find(|id| self.nodes[id].kind == 1)
                    .filter(|id| self.nodes[id].name == "html");
                let attr = &[100, 105, 114];
                if let SetDocumentDir(text) = op {
                    if let Some(root) = root {
                        self.set_attr(root, attr, Some(text))?;
                    }
                    Value::Undefined
                } else {
                    let raw = root
                        .map(|id| self.attr(id, attr))
                        .transpose()?
                        .flatten()
                        .unwrap_or_default();
                    let dir = String::from_utf16_lossy(&raw).to_ascii_lowercase();
                    Value::String(if matches!(dir.as_str(), "ltr" | "rtl" | "auto") {
                        dir.encode_utf16().collect()
                    } else {
                        Vec::new()
                    })
                }
            }
        };
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::{Effects, Value};
    use crate::{WebOperation, dom::Dom};

    #[test]
    fn same_node_uses_rust_operation_and_node_identity() {
        let mut dom = Dom::default();
        let document = dom.document(1, true);
        let tag: Vec<u16> = "div".encode_utf16().collect();
        let first = dom.element(document, &tag).unwrap();
        let second = dom.element(document, &tag).unwrap();
        for (other, expected) in [(Some(first), true), (Some(second), false), (None, false)] {
            assert_eq!(
                dom.web_api(
                    first,
                    WebOperation::IsSameNode(other),
                    &mut Effects::default()
                )
                .unwrap(),
                Value::Boolean(expected)
            );
        }
    }

    #[test]
    fn get_root_node_walks_to_document_or_detached_root() {
        let mut dom = Dom::default();
        let document = dom.document(1, true);
        let body = dom.document_child(document, "body").unwrap();
        let child = dom
            .element(document, &"div".encode_utf16().collect::<Vec<_>>())
            .unwrap();
        dom.append(body, child).unwrap();
        let root = |d: &mut Dom| {
            d.web_api(
                child,
                WebOperation::GetRootNode(false),
                &mut Effects::default(),
            )
            .unwrap()
        };
        assert_eq!(root(&mut dom), Value::Node(document));
        dom.remove(body, child).unwrap();
        assert_eq!(root(&mut dom), Value::Node(child));
    }
}
