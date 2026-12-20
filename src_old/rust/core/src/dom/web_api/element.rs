macro_rules! element_members {
    ([$next:ident $(, $rest:ident)*] $($tail:tt)*) => {
        $next! {
            [$($rest),*]
            "Element" (dom, id, effects) {
                properties {
                    "localName" LocalName = 41 -> String {
                        Value::String(dom.node(id)?.name.encode_utf16().collect())
                    }
                    "tagName" ElementTagName = 161 -> String {
                        Value::String(dom.node(id)?.name.to_ascii_uppercase().encode_utf16().collect())
                    }
                    "id" GetId = 42 -> String {
                        dom.read_reflection(id, &[105, 100])?
                    } set SetId = 43 (value: String) {
                        dom.write_reflection(id, &[105, 100], value, effects)?
                    }
                    "className" GetClassName = 44 -> String {
                        dom.read_reflection(id, super::tokens::CLASS)?
                    } set SetClassName = 45 (value: String) {
                        dom.write_reflection(id, super::tokens::CLASS, value, effects)?
                    }
                }
                methods {
                    "getAttribute" GetAttribute = 7 (key: String) -> NullableString Read {
                        dom.attr(id, key)?.map_or(Value::Null, Value::String)
                    }
                    "hasAttribute" HasAttribute = 22 (key: String) -> Boolean Read {
                        Value::Boolean(dom.attr(id, key)?.is_some())
                    }
                    "hasAttributes" HasAttributes = 135 () -> Boolean Read {
                        Value::Boolean(!dom.node(id)?.attrs.is_empty())
                    }
                    "getAttributeNames" GetAttributeNames = 139 () -> StringArray Read {
                        Value::Array(dom.node(id)?.attrs.keys()
                            .map(|name| Value::String(name.encode_utf16().collect())).collect())
                    }
                    "setAttribute" SetAttribute = 8 (key: String, value: String) -> Void Write {
                        dom.write_reflection(id, key, value, effects)?
                    }
                    "removeAttribute" RemoveAttribute = 9 (key: String) -> Void Write {
                        *effects = dom.run_dom(Command {
                            op: super::command::DomOperation::RemoveAttribute,
                            target: id, related: 0, number: 0, first: key, second: &[],
                        })?.effects;
                        Value::Undefined
                    }
                    "toggleAttribute" ToggleAttribute = 136 (key: String, force: OptionalBoolean) -> Boolean Write {
                        let name = super::checked_name(key)?.to_ascii_lowercase();
                        let present = dom.node(id)?.attrs.contains_key(&name);
                        let wanted = force.unwrap_or(!present);
                        if present != wanted {
                            *effects = dom.run_dom(Command {
                                op: if wanted {
                                    super::command::DomOperation::SetAttribute
                                } else {
                                    super::command::DomOperation::RemoveAttribute
                                },
                                target: id, related: 0, number: 0, first: key, second: &[],
                            })?.effects;
                        }
                        Value::Boolean(wanted)
                    }
                }
            }
            $($tail)*
        }
    };
}
