//! Stable IDL calls with ordinary arguments. Special V8 objects use dedicated adapters.
use crate::registry::{
    BindingOp, METHODS, OPS, OperationAdapter, PROPERTIES, Parameter, REFLECTIONS, ReflectionKind,
    ResultKind, Signature,
};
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
                Parameter::String => ("&'a [u16]", "String(v) => v"),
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
    for (_, _, get, result, set) in PROPERTIES {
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
    use ResultKind::*;
    header.push_str(
        r#"
#include "dom_abi.h"
namespace idl_abi {
// Exotic property hooks use the same Rust signatures as public methods.
struct PropertyRoutes { BindingOp length{}, index{}, name{}; };
constexpr PropertyRoutes Properties(Receiver receiver) {
  switch (receiver) {
"#,
    );
    for (owner, length, index, name) in crate::registry::INDEXED {
        let named = name.map_or_else(std::string::String::new, |op| {
            format!(", BindingOp::{op:?}")
        });
        writeln!(header,"    case Receiver::{owner}: return {{BindingOp::{length:?}, BindingOp::{index:?}{named}}};").unwrap();
    }
    header.push_str(r#"    default: return {};
  }
}
enum class DomResult {Node, String, NullableString, Boolean, Integer, Void};
enum class Param {UnsignedLong, String, Boolean, Node, NullableNode, OptionalBoolean, OptionalString, VariadicStrings, BooleanDictionary};
struct Parameter { Param type; const char* key = nullptr; bool fallback = false; };
struct Signature { unsigned required, count; const Parameter* items; };
struct DomRoute { DomOperation op; Signature args; DomResult result; std::uint64_t flag; const char* reflected = nullptr; bool web = false;
  static DomRoute Web(Signature args) { return {{}, args, DomResult::Void, 0, nullptr, true}; }
};
inline DomRoute Route(BindingOp code) {
  switch (code) {
"#,
    );
    for (_, _, get, _, setter) in PROPERTIES {
        let mut emit = |op: BindingOp, args: &Signature| {
            writeln!(
                header,
                "    case BindingOp::{op:?}: return DomRoute::Web({});",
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
            "    case BindingOp::{op:?}: return DomRoute::Web({args});"
        )
        .unwrap();
    }
    for &(op, adapter) in OPS {
        if let Some(r) = REFLECTIONS.iter().find(|r| r.get == op || r.set == op) {
            let (operation, args, result) = match (&r.kind, r.get == op) {
                (ReflectionKind::String, true) => ("ReadAttribute", Signature(&[]), String),
                (ReflectionKind::Boolean, true) => ("ReadAttribute", Signature(&[]), Boolean),
                (ReflectionKind::String, false) => {
                    ("SetAttribute", Signature(&[Parameter::String]), Void)
                }
                (ReflectionKind::Boolean, false) => {
                    ("SetAttribute", Signature(&[Parameter::Boolean]), Void)
                }
            };
            writeln!(header, r#"    case BindingOp::{op:?}: return {{DomOperation::{operation}, {}, DomResult::{result:?}, 0, {:?}}};"#,signature(&args),r.key).unwrap();
            continue;
        }
        if op == SetScriptSrc {
            writeln!(header,r#"    case BindingOp::SetScriptSrc: return {{DomOperation::SetAttribute, {}, DomResult::Void, 0, "src"}};"#,signature(&Signature(&[Parameter::String]))).unwrap();
            continue;
        }
        let (operation, args, result, flag) = match op {
            ScriptSrc => ("ScriptSrc", Signature(&[]), String, 0),
            ScriptAsync => ("ScriptAsync", Signature(&[]), Boolean, 0),
            SetScriptAsync => ("SetScriptAsync", Signature(&[Parameter::Boolean]), Void, 0),
            NodeName | LocalName => (
                "ReadNodeName",
                Signature(&[]),
                String,
                (op == NodeName) as u64,
            ),
            _ if adapter == OperationAdapter::NodeProperty => {
                let prop = if op == DocumentElement {
                    "FirstElementChild".to_owned()
                } else {
                    format!("{op:?}")
                };
                let ty = match op {
                    NodeType => Integer,
                    IsConnected => Boolean,
                    _ => Node,
                };
                writeln!(header,"    case BindingOp::{op:?}: return {{DomOperation::ReadNodeProperty, {{}}, DomResult::{ty:?}, static_cast<std::uint64_t>(DomNodeProperty::{prop})}};").unwrap();
                continue;
            }
            _ => continue,
        };
        writeln!(header,"    case BindingOp::{op:?}: return {{DomOperation::{operation}, {}, DomResult::{result:?}, {flag}}};",signature(&args)).unwrap();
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
    header.push_str("};\ninline constexpr EnumValue<std::uint64_t> ObserverOptions[] = {\n");
    for (name, bit) in crate::registry::OBSERVER_OPTIONS {
        writeln!(header, "  {{{name:?}, {bit}}},").unwrap();
    }
    header.push_str("};\ninline constexpr const char* EventOptions[] = {");
    for key in crate::registry::EVENT_OPTIONS {
        write!(header, "{key:?},").unwrap();
    }
    header.push_str("};\nenum class Constructor { Illegal, Event, Rejection, Observer, Resource };\nconstexpr Constructor ConstructorFor(BindingOp op) { switch (op) {\n");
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
