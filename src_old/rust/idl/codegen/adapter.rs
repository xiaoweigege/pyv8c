//! Stable IDL calls with ordinary arguments. Special V8 objects use dedicated adapters.
use crate::registry::{BindingOp, METHODS, Parameter, ResultKind, Signature, properties};
use std::fmt::Write;

// Generate payload-bearing variants and a strict wire decoder together. The
// browser implementation never indexes an argument slice or reads ABI tags.
pub fn rust_operations() -> String {
    let mut variants = String::new();
    let mut decode = String::new();
    let mut effects = String::new();
    let mut returns = String::new();
    let mut emit = |op: BindingOp, args: &[Parameter], writes: bool, result: &ResultKind| {
        let mut types = Vec::new();
        let mut values = Vec::new();
        for p in args {
            if matches!(p, Parameter::VariadicStrings) {
                types.push("Vec<&'a [u16]>");
                values.push("args.by_ref().map(|v|match v? {String(s)=>Some(s),_=>None}).collect::<Option<Vec<_>>>()?".to_owned());
                continue;
            }
            let (ty, convert) = match p {
                Parameter::VariadicStrings => unreachable!(),
                Parameter::OptionalString => {
                    ("Option<&'a [u16]>", "String(v) => Some(v), Missing => None")
                }
                Parameter::String | Parameter::NullToEmptyString => ("&'a [u16]", "String(v) => v"),
                Parameter::UnsignedLong => ("u32", "UnsignedLong(v) => v"),
                Parameter::Boolean | Parameter::BooleanDictionary(..) => {
                    ("bool", "Boolean(v) => v")
                }
                Parameter::OptionalBoolean => {
                    ("Option<bool>", "Boolean(v) => Some(v), Missing => None")
                }
                Parameter::Node => ("u64", "Node(v) => v"),
                Parameter::NullableNode => ("Option<u64>", "Node(v) => Some(v), Null => None"),
            };
            types.push(ty);
            values.push(format!(
                "match args.next()?? {{ {convert}, _ => return None }}"
            ));
        }
        let tuple = |things: &[&str]| {
            if things.is_empty() {
                String::new()
            } else {
                format!("({})", things.join(","))
            }
        };
        let pattern = if args.is_empty() { "" } else { "(..)" };
        writeln!(returns, "Self::{op:?}{pattern} => WebType::{result:?},").unwrap();
        writeln!(variants, "{op:?}{},", tuple(&types)).unwrap();
        writeln!(
            decode,
            "{} => Self::{op:?}{},",
            op as u16,
            tuple(&values.iter().map(String::as_str).collect::<Vec<_>>())
        )
        .unwrap();
        writeln!(effects, "Self::{op:?}{} => {writes},", pattern).unwrap();
    };
    for m in METHODS {
        emit(
            m.op,
            m.args.0,
            matches!(m.access, crate::registry::Access::Write),
            &m.result,
        );
    }
    for (_, _, get, result, set) in properties() {
        emit(*get, &[], false, result);
        if let Some((op, args)) = set {
            emit(*op, args.0, true, &ResultKind::Void);
        }
    }
    format!(
        r#"
    pub enum WebValue<'a> {{ String(&'a [u16]), Boolean(bool), Node(u64), UnsignedLong(u32), Null, Missing }}
    pub enum WebOperation<'a> {{ {variants} }}
    impl<'a> WebOperation<'a> {{
        pub fn decode(id:u32,mut args:impl Iterator<Item=Option<WebValue<'a>>>) -> Option<Self> {{
            use WebValue::*;
            let call=match id {{ {decode} _=>return None }};
            args.next().is_none().then_some(call)
        }}
        pub fn result_type(&self)->WebType {{match self {{ {returns} }} }}
        pub fn mutates_dom(&self)->bool {{match self {{ {effects} }} }}
    }}"#
    )
}

fn signature(args: &Signature) -> String {
    if args.0.is_empty() {
        return "{}".into();
    }
    let mut fields = String::new();
    for p in args.0 {
        match p {
            Parameter::BooleanDictionary(key, default) => write!(
                fields,
                "Parameter{{Param::BooleanDictionary,{key:?},{default}}},"
            )
            .unwrap(),
            _ => write!(fields, "Parameter{{Param::{p:?}}},").unwrap(),
        }
    }
    format!(
        "{{{}, {}, []() {{ static constexpr Parameter items[] = {{{fields}}}; return items; }}()}}",
        args.arity(),
        args.0.len()
    )
}

pub fn emit(header: &mut String) {
    use BindingOp::*;
    header.push_str(
        r#"
#include "dom_abi.h"
namespace idl_abi {
// Exotic property hooks use the same Rust signatures as public methods.
struct PropertyRoutes { BindingOp length{}, index{}, name{}, names{}; };
constexpr PropertyRoutes Properties(Receiver receiver) {
  switch (receiver) {
"#,
    );
    for (owner, length, index, name) in crate::registry::INDEXED {
        let named = name.map_or_else(std::string::String::new, |(op, names)| {
            format!(", BindingOp::{op:?}, BindingOp::{names:?}")
        });
        writeln!(header,"    case Receiver::{owner}: return {{BindingOp::{length:?}, BindingOp::{index:?}{named}}};").unwrap();
    }
    header.push_str(r#"    default: return {};
  }
}
enum class Param {UnsignedLong, String, NullToEmptyString, Boolean, Node, NullableNode, OptionalBoolean, OptionalString, VariadicStrings, BooleanDictionary};
struct Parameter { Param type; const char* key = nullptr; bool fallback = false; };
struct Signature { unsigned required, count; const Parameter* items; };
struct WebRoute { Signature args; };
inline WebRoute Route(BindingOp code) {
  switch (code) {
"#,
    );
    for (_, _, get, _, setter) in properties() {
        let mut emit = |op: BindingOp, args: &Signature| {
            writeln!(
                header,
                "    case BindingOp::{op:?}: return WebRoute{{{}}};",
                signature(args)
            )
            .unwrap();
        };
        emit(*get, &Signature(&[]));
        if let Some((op, args)) = setter {
            emit(*op, args);
        }
    }
    for method in METHODS {
        let op = method.op;
        let args = signature(&method.args);
        writeln!(
            header,
            "    case BindingOp::{op:?}: return WebRoute{{{args}}};"
        )
        .unwrap();
    }
    header.push_str("    default: return {};\n  }\n}\n}\n");
    header.push_str(
        r#"#include "resource_abi.h"
namespace idl_abi {
template<class T> struct EnumValue { const char* name; T value; };
inline constexpr EnumValue<PageResource> RequestCredentials[] = {
"#,
    );
    for (name, variant) in crate::registry::REQUEST_CREDENTIALS {
        writeln!(header, "  {{{name:?}, PageResource::{variant}}},").unwrap();
    }
    header.push_str("};\nenum class Conversion { Boolean, Strings, Enumeration, String, NullableObject, Unsupported };\nstruct Field { const char* key; Conversion type; std::uint64_t bit, present; };\n");
    for &(name, fields) in crate::registry::DICTIONARIES {
        assert!(fields.windows(2).all(|w| w[0].0 < w[1].0));
        writeln!(header, "inline constexpr Field {name}[] = {{").unwrap();
        for (key, ty, bit, present) in fields {
            writeln!(
                header,
                "  {{{key:?}, Conversion::{ty:?}, {bit}, {present}}},"
            )
            .unwrap();
        }
        header.push_str("};\n");
    }
    header.push_str("struct Handler { const char* type; bool read; };\nconstexpr Handler HandlerFor(BindingOp op) { switch (op) {\n");
    let mut handlers = std::collections::BTreeMap::new();
    for &(_, _, members) in crate::registry::MEMBERS {
        for (key, target) in members {
            if let (Some(name), crate::registry::Target::Attribute(get, Some(set))) =
                (key.strip_prefix("on"), target)
            {
                for (op, read) in [(get, true), (set, false)] {
                    let row = format!("case BindingOp::{op:?}: return {{{name:?}, {read}}};\n");
                    if let Some(prev) = handlers.insert(*op as u16, row.clone()) {
                        assert_eq!(prev, row);
                    }
                }
            }
        }
    }
    for row in handlers.values() {
        header.push_str(row);
    }
    header.push_str("default: return {nullptr, false}; } }\n");
    header.push_str("enum class BodyReader { None, Text, Json };\nconstexpr BodyReader ReaderFor(BindingOp op) { switch (op) {\n");
    for &(op, kind) in crate::registry::BODY_READERS {
        writeln!(header, "case BindingOp::{op:?}: return BodyReader::{kind};").unwrap();
    }
    header.push_str("default: return BodyReader::None; } }\n");
    header.push_str("enum class Constructor { Illegal, Event, Rejection, Observer, Resource, DocumentFactory };\nconstexpr Constructor ConstructorFor(BindingOp op) { switch (op) {\n");
    let mut emitted = std::collections::BTreeSet::new();
    for &(_, op) in crate::registry::CONSTRUCTORS {
        if !emitted.insert(op as u16) {
            continue;
        }
        let kind = match op {
            ControllerConstructor => "Resource",
            ObserverConstructor => "Observer",
            EventConstructor => "Event",
            RejectionConstructor => "Rejection",
            IllegalConstructor | Unsupported => continue,
            _ if METHODS
                .iter()
                .any(|m| m.op == op && m.owners.is_empty() && m.result == ResultKind::Node) =>
            {
                "DocumentFactory"
            }
            _ => panic!("unclassified constructor {op:?}"),
        };
        writeln!(
            header,
            "case BindingOp::{op:?}: return Constructor::{kind};"
        )
        .unwrap();
    }
    header.push_str("default: return Constructor::Illegal; } }\n}\n");
}
