macro_rules! response_members {
    ([$next:ident $(, $rest:ident)*] $($tail:tt)*) => {
        $next! {
            [$($rest),*]
            "Response" (dom, id, _effects) {
                properties {
                    "status" ResponseStatus = 108 -> Integer {
                        Value::Integer(dom.native::<crate::fetch::ResponseState>(id)?.status as i32)
                    }
                    "url" ResponseUrl = 109 -> String {
                        Value::String(dom.native::<crate::fetch::ResponseState>(id)?.url.encode_utf16().collect())
                    }
                    "bodyUsed" BodyUsed = 116 -> Boolean {
                        Value::Boolean(dom.native::<crate::fetch::ResponseState>(id)?.body.is_none())
                    }
                }
                methods {}
            }
            $($tail)*
        }
    };
}
