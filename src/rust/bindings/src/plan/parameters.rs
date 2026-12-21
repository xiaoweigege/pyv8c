//! Link only verified input shapes. A package cannot choose a native call
//! target, change its arity or turn a string argument into an object handle.
use super::{ABSENT, Action, Builder, Declaration, Definition, Optionality, Signature, Slot, Type};
use anyhow::{Context, Result, ensure};
use pyv8c_web::service::Param;

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum Conversion {
    Text,
    Boolean,
    Node,
    BooleanField,
    NodeOrText,
    Index,
    NullToEmpty,
    StringOptions,
    InvertedBooleanOptions,
}

#[repr(C)]
pub(crate) struct Parameter {
    pub kind: Conversion,
    flags: u32,
    name: u32,
    reserved_field: u32,
}
const _: () = assert!(size_of::<Parameter>() == 16);
const OPTIONAL: u32 = 1;
const NULLABLE: u32 = 2;
const VARIADIC: u32 = 4;
impl Parameter {
    pub fn optional(&self) -> bool {
        self.flags & OPTIONAL != 0
    }
    pub fn nullable(&self) -> bool {
        self.flags & NULLABLE != 0
    }
    pub fn variadic(&self) -> bool {
        self.flags & VARIADIC != 0
    }
}

fn named(ty: &Type, name: &str) -> bool {
    ty.kind == "named" && ty.name.as_deref() == Some(name) && ty.annotations.is_empty()
}

fn union(ty: &Type, names: &[&str]) -> bool {
    ty.kind == "union"
        && ty.members.len() == names.len()
        && ty
            .members
            .iter()
            .zip(names)
            .all(|(item, name)| named(item, name))
}

fn matches_type(param: Param, ty: &Type) -> bool {
    use Param::*;
    if param == NullToEmpty {
        return ty.kind == "named"
            && ty.name.as_deref() == Some("DOMString")
            && ty.annotations == ["LegacyNullToEmptyString"];
    }
    if !ty.annotations.is_empty() {
        return false;
    }
    let nested = ty.inner.as_deref();
    match param {
        NullToEmpty => unreachable!(),
        Index => named(ty, "unsigned long"),
        CreationOptions => union(ty, &["DOMString", "ElementCreationOptions"]),
        ImportOptions => named(ty, "boolean") || union(ty, &["boolean", "ImportNodeOptions"]),
        String | OptionalString(_) | OptionalText => named(ty, "DOMString"),
        NullableString => {
            ty.kind == "nullable"
                && nested.is_some_and(|inner| {
                    named(inner, "DOMString") || union(inner, &["DOMString", "TrustedScript"])
                })
        }
        Boolean | OptionalBool | DefaultFalse => named(ty, "boolean"),
        Node => named(ty, "Node"),
        NullableNode => ty.kind == "nullable" && nested.is_some_and(|t| named(t, "Node")),
        BoolOptions { dictionary, .. } => named(ty, dictionary),
        NodesOrStrings => {
            ty.kind == "variadic"
                && nested.is_some_and(|inner| {
                    union(inner, &["Node", "DOMString"])
                        || union(inner, &["Node", "DOMString", "TrustedScript"])
                })
        }
    }
}

fn compatible(signature: &Signature, params: &[Param]) -> bool {
    signature.arguments.len() == params.len()
        && signature.arguments.iter().zip(params).all(|(arg, &param)| {
            let optionality = match param {
                Param::OptionalBool
                | Param::OptionalText
                | Param::DefaultFalse
                | Param::ImportOptions
                | Param::OptionalString(_)
                | Param::BoolOptions { .. } => Optionality::Optional,
                Param::NodesOrStrings => Optionality::Variadic,
                _ => Optionality::Required,
            };
            arg.optionality == optionality && matches_type(param, &arg.ty)
        })
}

impl Builder<'_> {
    pub(super) fn service_parameters(
        &mut self,
        slot: &mut Slot,
        owner: &Definition,
        member: Option<&Declaration>,
        action: Action,
        params: &[Param],
    ) -> Result<()> {
        slot.first = self.plan.parameters.len().try_into()?;
        slot.count = params.len().try_into()?;
        if action == Action::Get {
            ensure!(
                params.is_empty() && member.is_some_and(|m| !m.is_static && m.kind == "attribute"),
                "incompatible getter"
            );
            if owner.name == "Window" {
                slot.cache = match self.plan.name(slot.member) {
                    "navigator" => 1,
                    "screen" => 2,
                    "performance" => 3,
                    _ => 0,
                };
            }
            return Ok(());
        }
        let overloads = if action == Action::Construct {
            &owner.constructors
        } else {
            let item = member.context("missing service declaration")?;
            ensure!(!item.is_static, "unexpected static service");
            if action == Action::Set {
                ensure!(
                    item.readonly == Some(false)
                        && params.len() == 1
                        && matches_type(params[0], &item.result),
                    "incompatible setter"
                );
                // A missing setter value is converted as JS undefined.
                self.parameter(params[0])?;
                return Ok(());
            }
            &item.overloads
        };
        // Chromium spells createElement's optional union as two overloads.
        let creation = params.last() == Some(&Param::CreationOptions);
        if creation {
            ensure!(
                overloads
                    .iter()
                    .any(|s| compatible(s, &params[..params.len() - 1])),
                "missing short creation overload"
            );
        }
        let mut candidates = overloads.iter().filter(|s| compatible(s, params));
        let signature = candidates
            .next()
            .context("missing compatible service signature")?;
        ensure!(candidates.next().is_none(), "ambiguous service signature");
        slot.required = (signature.required_arguments - usize::from(creation)).try_into()?;
        if action == Action::Construct
            && matches!(owner.name.as_str(), "DocumentFragment" | "Text" | "Comment")
        {
            slot.cache = 3; // constructor requires the current document
        }
        for (i, &param) in params.iter().enumerate() {
            let default = signature.arguments[i].default.as_deref();
            let valid = match param {
                Param::DefaultFalse | Param::ImportOptions => default == Some("false"),
                Param::BoolOptions { .. } => default == Some("{}"),
                Param::OptionalString(value) => {
                    default
                        .and_then(|s| serde_json::from_str::<String>(s).ok())
                        .as_deref()
                        == Some(value)
                }
                _ => default.is_none(),
            };
            ensure!(valid, "incompatible service default");
            if param == Param::ImportOptions && named(&signature.arguments[i].ty, "boolean") {
                self.parameter(Param::DefaultFalse)?;
            } else {
                self.parameter(param)?;
            }
        }
        Ok(())
    }

    fn parameter(&mut self, param: Param) -> Result<()> {
        use Conversion::*;
        let mut name = ABSENT;
        let mut reserved_field = ABSENT;
        let (kind, flags) =
            match param {
                Param::String => (Text, 0),
                Param::Index => (Index, 0),
                Param::Boolean => (Boolean, 0),
                Param::NullToEmpty => (NullToEmpty, 0),
                Param::DefaultFalse => (Boolean, OPTIONAL),
                Param::OptionalText => (Text, OPTIONAL),
                Param::CreationOptions | Param::ImportOptions => {
                    let (dictionary, field, conversion) = if param == Param::CreationOptions {
                        ("ElementCreationOptions", "is", StringOptions)
                    } else {
                        ("ImportNodeOptions", "selfOnly", InvertedBooleanOptions)
                    };
                    let dict = self
                        .package
                        .dictionary(dictionary)
                        .context("missing node options")?;
                    let member = dict
                        .members
                        .iter()
                        .find(|m| m.name == field)
                        .context("missing node option")?;
                    ensure!(
                        !member.required
                            && named(
                                &member.ty,
                                if conversion == StringOptions {
                                    "DOMString"
                                } else {
                                    "boolean"
                                }
                            ),
                        "incompatible node option"
                    );
                    if dict.members.iter().any(|m| {
                        m.name == "customElementRegistry" && m.extended_attributes.is_empty()
                    }) {
                        reserved_field = self.offset("customElementRegistry")?;
                    }
                    name = self.offset(field)?;
                    (conversion, OPTIONAL)
                }
                Param::NullableString => (Text, NULLABLE),
                Param::OptionalString(_) => (Text, OPTIONAL),
                Param::OptionalBool => (Boolean, OPTIONAL),
                Param::Node => (Node, 0),
                Param::NullableNode => (Node, NULLABLE),
                Param::NodesOrStrings => (NodeOrText, VARIADIC),
                Param::BoolOptions { dictionary, field } => {
                    let dict = self
                        .package
                        .dictionary(dictionary)
                        .context("missing options")?;
                    let [member] = dict.members.as_slice() else {
                        anyhow::bail!("expected one option")
                    };
                    ensure!(
                        dict.parent.is_none()
                            && member.name == field
                            && !member.required
                            && member.default.as_deref() == Some("false")
                            && named(&member.ty, "boolean"),
                        "unsupported options"
                    );
                    name = self.offset(&member.name)?;
                    (BooleanField, 0)
                }
            };
        self.plan.parameters.push(Parameter {
            kind,
            flags,
            name,
            reserved_field,
        });
        Ok(())
    }
}

#[cfg(test)]
pub(super) fn check_dom_signatures(package: &pyv8c_idl::IdlPackage) -> Result<()> {
    use Param::*;
    let definitions = package.definitions()?;
    let accepts = |owner: &str, key: &str, params: &[Param]| {
        definitions[owner]
            .members
            .iter()
            .find(|m| m.name == key)
            .unwrap()
            .overloads
            .iter()
            .filter(|s| compatible(s, params))
            .count()
            == 1
    };
    assert!(accepts(
        "Element",
        "setAttributeNS",
        &[NullableString, String, String]
    ));
    assert!(accepts("Element", "append", &[NodesOrStrings]));
    assert!(accepts("Node", "insertBefore", &[Node, NullableNode]));
    assert!(!accepts("Node", "insertBefore", &[Node, Node]));
    assert!(!accepts("Element", "append", &[String]));
    Ok(())
}
