//! Synchronous Web IDL operations. Only the trusted linker supplies operation IDs.
use super::{
    Dom, Result,
    command::{Command, Effects},
    document::Ready,
};

use crate::WebOperation;
use crate::WebResult as Value;

include!("web_api/members.rs");

macro_rules! call_pattern {
    ($op:ident()) => { WebOperation::$op };
    ($op:ident($($arg:ident),+)) => { WebOperation::$op($($arg),+) };
}
macro_rules! run_member {
    (Read, ($this:ident, $target:ident, $effects:ident), ($dom:ident, $id:ident, $fx:ident), $body:block) => {{
        let ($dom, $id) = (&*$this, $target);
        $body
    }};
    (Write, ($this:ident, $target:ident, $effects:ident), ($dom:ident, $id:ident, $fx:ident), $body:block) => {{
        let ($dom, $id, $fx) = (&mut *$this, $target, &mut *$effects);
        $body
    }};
}
macro_rules! emit_members {
    ($ops:tt $methods:tt $props:tt
        [$( ($dom:ident, $id:ident, $fx:ident) {
            $( $variant:ident ($($arg:ident),*) $access:ident => $body:block, )*
        })+]
        ($this:ident, $target:ident, $effects:ident, $op:ident) { $($other:tt)* }
    ) => {
        match $op {
            $( $( call_pattern!($variant($($arg),*)) =>
                run_member!($access, ($this, $target, $effects), ($dom, $id, $fx), $body), )* )+
            $($other)*
        }
    };
}

impl Dom {
    fn character_data(&self, id: u64) -> Result<&[u16]> {
        let node = self.node(id)?;
        if !matches!(node.kind, 3 | 8) {
            return Err(crate::error::ErrorCode::InvalidArgument as i32);
        }
        Ok(&node.text)
    }

    fn create_comment(&mut self, document: u64, text: &[u16]) -> Result<Value> {
        let owner = self.node(document)?;
        if owner.kind != 9 {
            return Err(super::HIERARCHY);
        }
        let id = self.allocate(8, owner.realm, document, "#comment");
        self.nodes.get_mut(&id).unwrap().text = text.to_vec();
        Ok(Value::Node(id))
    }

    fn read_reflection(&self, id: u64, key: &[u16]) -> Result<Value> {
        Ok(Value::String(self.attr(id, key)?.unwrap_or_default()))
    }

    fn write_reflection(
        &mut self,
        target: u64,
        first: &[u16],
        second: &[u16],
        effects: &mut Effects,
    ) -> Result<Value> {
        *effects = self
            .run_dom(Command {
                op: super::command::DomOperation::SetAttribute,
                target,
                related: 0,
                number: 0,
                first,
                second,
            })?
            .effects;
        Ok(Value::Undefined)
    }

    fn reflected_attribute(op: &WebOperation<'_>) -> Option<&'static [u16]> {
        use WebOperation::*;
        Some(match op {
            FrameSrc | SetFrameSrc(_) | ScriptSrc | SetScriptSrc(_) => &[115, 114, 99],
            FrameSrcdoc | SetFrameSrcdoc(_) => &[115, 114, 99, 100, 111, 99],
            ScriptType | SetScriptType(_) => &[116, 121, 112, 101],
            ScriptNoModule | SetScriptNoModule(_) => &[110, 111, 109, 111, 100, 117, 108, 101],
            GetTitle | SetTitle(_) => &[116, 105, 116, 108, 101],
            GetLang | SetLang(_) => &[108, 97, 110, 103],
            _ => return None,
        })
    }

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
        let result = web_members! { (self, target, effects, op) {
            FrameSrc | FrameSrcdoc | ScriptSrc | ScriptType | GetTitle | GetLang =>
                self.read_reflection(target, Self::reflected_attribute(&op).unwrap())?,
            SetFrameSrc(value) | SetFrameSrcdoc(value) | SetScriptSrc(value)
            | SetScriptType(value) | SetTitle(value) | SetLang(value) =>
                self.write_reflection(target, Self::reflected_attribute(&op).unwrap(), value, effects)?,
            ScriptNoModule => Value::Boolean(
                self.attr(target, Self::reflected_attribute(&op).unwrap())?
                    .is_some(),
            ),
            SetScriptNoModule(enabled) => {
                let command = Command {
                    op: if enabled {
                        super::command::DomOperation::SetAttribute
                    } else {
                        super::command::DomOperation::RemoveAttribute
                    },
                    target,
                    related: 0,
                    number: 0,
                    first: Self::reflected_attribute(&op).unwrap(),
                    second: &[],
                };
                *effects = self.run_dom(command)?.effects;
                Value::Undefined
            }
            ScriptAsync => Value::Boolean(self.script_async(target)?),
            SetScriptAsync(value) => {
                self.set_script_async(target, value)?;
                Value::Undefined
            }
            DocumentElement => Value::node(
                receiver?
                    .children
                    .iter()
                    .copied()
                    .find(|id| self.nodes[id].kind == 1)
                    .unwrap_or(0),
            ),
            Body => Value::node(self.document_child(target, "body")?),
            Head => Value::node(self.document_child(target, "head")?),
            ScriptText | ScriptTextContent | ScriptInnerText => {
                Value::String(self.text_content(target)?)
            }
            SetScriptText(value) | SetScriptTextContent(value) | SetScriptInnerText(value) => {
                self.set_script_text(target, value)?;
                effects.scripts = self.script_candidates(target, false);
                Value::Undefined
            }
            DocumentUrl => Value::String(self.document_url(target).encode_utf16().collect()),
            DocumentUri => Value::String(self.document_url(target).encode_utf16().collect()),
            ReadyState => {
                let name = match self.ready_state(target)? {
                    Ready::Loading => "loading",
                    Ready::Interactive => "interactive",
                    Ready::Complete => "complete",
                };
                Value::String(name.encode_utf16().collect())
            }
            CurrentScript => Value::node(self.current_script(target)),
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
            QuerySelector(selector) => Value::node(self.query(target, selector, false)?),
            AppendChild(_) | RemoveChild(_)
            | AdoptNode(_) | Remove => {
                use super::command::DomOperation as P;
                let (op, related, first, second): (_, _, &[u16], &[u16]) = match op {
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
            CreateElement(tag) => Value::Node(self.element(target, tag)?),
            CreateTextNode(text) => {
                if receiver?.kind != 9 {
                    return Err(super::HIERARCHY);
                }
                let id = self.allocate(3, receiver?.realm, target, "#text");
                self.nodes.get_mut(&id).unwrap().text = text.to_vec();
                Value::Node(id)
            }
            CollectionLength | CollectionItem(_) | NamedItem(_) | CollectionNames => {
                return self.collection_call(target, op);
            }
            ChildNodes | Children => return self.live_children(target, matches!(op, Children)),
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
            CommentConstructor(text) => self.create_comment(target, text.unwrap_or_default())?,
            SubstringData(offset, count) => {
                let tail = self.character_data(target)?
                    .get(offset as usize..)
                    .ok_or(super::INDEX_SIZE)?;
                Value::String(tail[..tail.len().min(count as usize)].to_vec())
            }
            GetRootNode(_composed) => {
                let mut root = target;
                loop {
                    let parent = self.node(root)?.parent;
                    if parent == 0 { break; }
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
        } };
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

    #[test]
    fn generic_dispatch_reads_node_and_document_properties() {
        let mut dom = Dom::default();
        let document = dom.document(1, true);
        dom.set_document_url(document, "https://example.test/page".into());
        let body = dom.document_child(document, "body").unwrap();
        let element = dom
            .element(document, &"div".encode_utf16().collect::<Vec<_>>())
            .unwrap();
        dom.append(body, element).unwrap();
        let text = dom.allocate(3, 1, document, "#text");
        dom.nodes.get_mut(&text).unwrap().text = "ok".encode_utf16().collect();
        dom.append(element, text).unwrap();

        let call =
            |dom: &mut Dom, target, op| dom.web_api(target, op, &mut Effects::default()).unwrap();
        assert_eq!(
            call(&mut dom, element, WebOperation::NodeType),
            Value::Integer(1)
        );
        assert_eq!(
            call(&mut dom, element, WebOperation::Parent),
            Value::Node(body)
        );
        assert_eq!(
            call(&mut dom, element, WebOperation::FirstChild),
            Value::Node(text)
        );
        assert_eq!(
            call(&mut dom, element, WebOperation::NodeName),
            Value::String("DIV".encode_utf16().collect())
        );
        assert_eq!(
            call(&mut dom, element, WebOperation::LocalName),
            Value::String("div".encode_utf16().collect())
        );
        assert_eq!(
            call(&mut dom, element, WebOperation::ElementTagName),
            Value::String("DIV".encode_utf16().collect())
        );
        assert_eq!(
            call(&mut dom, element, WebOperation::TextContent),
            Value::String("ok".encode_utf16().collect())
        );
        assert_eq!(
            call(&mut dom, document, WebOperation::TextContent),
            Value::Null
        );
        assert_eq!(
            call(&mut dom, document, WebOperation::DocumentUrl),
            Value::String("https://example.test/page".encode_utf16().collect())
        );
        assert_eq!(
            call(&mut dom, document, WebOperation::DocumentUri),
            Value::String("https://example.test/page".encode_utf16().collect())
        );
        assert_eq!(
            call(&mut dom, document, WebOperation::ReadyState),
            Value::String("complete".encode_utf16().collect())
        );
        assert_eq!(
            call(&mut dom, document, WebOperation::CurrentScript),
            Value::Null
        );
        assert_eq!(
            call(&mut dom, document, WebOperation::Body),
            Value::Node(body)
        );
        assert!(matches!(
            call(
                &mut dom,
                document,
                WebOperation::CreateComment(&"comment".encode_utf16().collect::<Vec<_>>())
            ),
            Value::Node(_)
        ));
    }

    #[test]
    fn generic_script_text_setter_keeps_script_scheduling_effects() {
        let mut dom = Dom::default();
        let document = dom.document(1, true);
        let body = dom.document_child(document, "body").unwrap();
        let script = dom
            .element(document, &"script".encode_utf16().collect::<Vec<_>>())
            .unwrap();
        dom.append(body, script).unwrap();
        let source: Vec<u16> = "globalThis.migrated = true".encode_utf16().collect();
        let mut effects = Effects::default();
        assert_eq!(
            dom.web_api(script, WebOperation::SetScriptText(&source), &mut effects)
                .unwrap(),
            Value::Undefined
        );
        assert_eq!(effects.scripts, [script]);
        assert_eq!(
            dom.web_api(script, WebOperation::ScriptText, &mut Effects::default())
                .unwrap(),
            Value::String(source)
        );
    }
}
