macro_rules! character_data_members {
    ([$next:ident $(, $rest:ident)*] $($tail:tt)*) => {
        $next! {
            [$($rest),*]
            "Document" (dom, id, _effects) {
                properties {}
                methods {
                    "createComment" CreateComment = 169 (text: String) -> Node Write {
                        dom.create_comment(id, text)?
                    }
                }
            }
            "CharacterData" (dom, id, _effects) {
                properties {
                    "length" DataLength = 170 -> Integer {
                        Value::Integer(dom.character_data(id)?.len() as i32)
                    }
                    "data" DataValue = 171 -> String {
                        Value::String(dom.character_data(id)?.to_vec())
                    } set SetDataValue = 172 (value: NullToEmptyString) {
                        dom.character_data(id)?;
                        dom.nodes.get_mut(&id).unwrap().text = value.to_vec();
                        Value::Undefined
                    }
                }
                methods {}
            }
            $($tail)*
        }
    };
}
