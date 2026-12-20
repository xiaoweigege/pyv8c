// The IDL build consumes signatures. Only core expands the bodies.
macro_rules! node_members {
    ([$next:ident $(, $rest:ident)*] $($tail:tt)*) => {
        $next! {
            [$($rest),*]
            "Node" (dom, id, _effects) {
                properties {
                    "nodeType" NodeType = 30 -> Integer {
                        Value::Integer(dom.node(id)?.kind as i32)
                    }
                    "ownerDocument" OwnerDocument = 31 -> Node {
                        let node = dom.node(id)?;
                        Value::node(if node.kind == 9 { 0 } else { node.document })
                    }
                    "parentNode" Parent = 32 -> Node { Value::node(dom.node(id)?.parent) }
                    "firstChild" FirstChild = 33 -> Node {
                        Value::node(dom.node(id)?.children.first().copied().unwrap_or(0))
                    }
                    "lastChild" LastChild = 34 -> Node {
                        Value::node(dom.node(id)?.children.last().copied().unwrap_or(0))
                    }
                    "isConnected" IsConnected = 38 -> Boolean { Value::Boolean(dom.connected(id)) }
                    "parentElement" ParentElement = 127 -> Node {
                        Value::node(dom.element_id(dom.node(id)?.parent))
                    }
                    "nextSibling" NextSibling = 35 -> Node {
                        let node = dom.node(id)?;
                        let sibling = if node.parent == 0 {
                            0
                        } else {
                            dom.node(node.parent)?.children.get(node.index + 1).copied().unwrap_or(0)
                        };
                        Value::node(sibling)
                    }
                    "previousSibling" PreviousSibling = 36 -> Node {
                        let node = dom.node(id)?;
                        let sibling = if node.parent == 0 {
                            0
                        } else {
                            let siblings = &dom.node(node.parent)?.children;
                            node.index.checked_sub(1).and_then(|index| siblings.get(index).copied()).unwrap_or(0)
                        };
                        Value::node(sibling)
                    }
                    "nodeName" NodeName = 40 -> String {
                        let node = dom.node(id)?;
                        Value::String(if node.kind == 1 {
                            node.name.to_ascii_uppercase().encode_utf16().collect()
                        } else {
                            node.name.encode_utf16().collect()
                        })
                    }
                    "textContent" TextContent = 63 -> NullableString {
                        if dom.node(id)?.kind == 9 { Value::Null } else { Value::String(dom.text_content(id)?) }
                    }
                }
                methods {
                    "contains" Contains = 123 (other: NullableNode) -> Boolean Read {
                        Value::Boolean(if let Some(other) = other {
                            dom.node(other)?;
                            dom.within(other, id)
                        } else {
                            false
                        })
                    }
                    "hasChildNodes" HasChildNodes = 124 () -> Boolean Read {
                        Value::Boolean(!dom.node(id)?.children.is_empty())
                    }
                    "isSameNode" IsSameNode = 125 (other: NullableNode) -> Boolean Read {
                        dom.node(id)?;
                        Value::Boolean(other == Some(id))
                    }
                    "compareDocumentPosition" CompareDocumentPosition = 133 (other: Node) -> Integer Read {
                        Value::Integer(dom.compare_position(id, other)? as i32)
                    }
                    "isEqualNode" IsEqualNode = 134 (other: NullableNode) -> Boolean Read {
                        Value::Boolean(match other {
                            Some(other) => dom.equal_tree(id, other)?,
                            None => false,
                        })
                    }
                }
            }
            $($tail)*
        }
    };
}
