//! Compile the intersection of a trusted input signature and the archive's
//! IDL. V8 only traverses these immutable argument and dictionary trees.
use super::{
    ABSENT, Action, Builder, Conversion as C, Declaration, Definition, Optionality, Parameter,
    Slot, Type,
    parameters::{NULLABLE, OPTIONAL, named},
};
use crate::data::{Input, Inputs};
use anyhow::{Context, Result, bail, ensure};
use pyv8c_idl::signature::Auxiliary;

const RESIZABLE: u32 = 16;
pub(super) const MISSING: u32 = 32;
const SHORT_OVERLOAD: u32 = 64;
const EXTERNAL: u32 = 128;
const FINITE_FLOAT: u32 = 256;
const FINITE_DOUBLE: u32 = 512;
fn optional_named(ty: &Type, name: &str) -> bool {
    ty.kind == "named"
        && ty.annotations.is_empty()
        && ty
            .name
            .as_deref()
            .and_then(|value| value.strip_prefix("optional "))
            == Some(name)
}
impl Parameter {
    pub(super) fn leaf(kind: C) -> Self {
        Self {
            kind,
            name: ABSENT,
            flags: 0,
            reserved_field: ABSENT,
        }
    }
}
impl Builder<'_> {
    pub(super) fn composite(&mut self, kind: C, children: Vec<Parameter>) -> Result<Parameter> {
        let mut node = Parameter::leaf(kind);
        node.flags = u32::from(u16::try_from(children.len())?) << 16;
        node.reserved_field = self.plan.parameters.len().try_into()?;
        self.plan.parameters.extend(children);
        Ok(node)
    }
}

impl Input {
    fn matches(self, ty: &Type) -> bool {
        use Input::*;
        if ty.kind == "typedef" && ty.annotations.is_empty() {
            return ty.inner.as_deref().is_some_and(|inner| self.matches(inner));
        }
        match self {
            Optional(p, _) | Overload(p) => p.matches(ty),
            ByteString => named(ty, "ByteString"),
            Double => named(ty, "double"),
            Float => named(ty, "float"),
            UnrestrictedDouble => named(ty, "unrestricted double"),
            Short => named(ty, "unsigned short"),
            Unsigned => named(ty, "unsigned long"),
            AsAny(_) | Json => named(ty, "any"),
            Nullable(p) => {
                ty.kind == "nullable"
                    && ty.annotations.is_empty()
                    && ty.inner.as_deref().is_some_and(|inner| p.matches(inner))
            }
            Text => {
                named(ty, "USVString")
                    || named(ty, "DOMString")
                    || named(ty, "optional USVString")
                    || named(ty, "optional DOMString")
            }
            Boolean => named(ty, "boolean") || named(ty, "optional boolean"),
            Integer => named(ty, "long long"),
            ClampedInteger => {
                ty.kind == "named"
                    && ty.name.as_deref() == Some("long long")
                    && ty.annotations == ["Clamp"]
            }
            Dictionary(name, _) | SubsetDictionary(name, _) | Native(name) | Enum(name, _) => {
                named(ty, name) || optional_named(ty, name)
            }
            Sequence(item) => {
                ty.kind == "sequence"
                    && ty.annotations.is_empty()
                    && ty.inner.as_deref().is_some_and(|t| item.matches(t))
            }
            StringRecord | ByteRecord => {
                let item = if matches!(self, ByteRecord) {
                    ByteString
                } else {
                    Text
                };
                ty.kind == "record"
                    && ty.annotations.is_empty()
                    && ty.key.as_deref().is_some_and(|t| item.matches(t))
                    && ty.value.as_deref().is_some_and(|t| item.matches(t))
            }
            Union(alternatives) => {
                ty.kind == "union"
                    && ty.annotations.is_empty()
                    && alternatives.len() == ty.members.len()
                    && alternatives
                        .iter()
                        .zip(&ty.members)
                        .all(|(p, t)| p.matches(t))
            }
            Buffer => named(ty, "ArrayBuffer"),
            View => named(ty, "ArrayBufferView"),
            Span => {
                ty.kind == "typedef"
                    && ty.annotations == ["PassAsSpan"]
                    && ty
                        .inner
                        .as_deref()
                        .is_some_and(|t| Union(&[Buffer, View]).matches(t))
            }
            WriteBack(..) => named(ty, "Uint8Array"),
            Serialize | Publish(_) => named(ty, "any"),
            Object => named(ty, "object"),
            AnyNull => named(ty, "any"),
            Callable => false, // synthetic forEach, not an ordinary IDL overload
        }
    }
    fn accepts(self, ty: &Type, optional: bool, fallback: Option<&str>) -> bool {
        let expected = match self {
            Self::Optional(_, default) => (true, default),
            Self::Dictionary(..) | Self::SubsetDictionary(..) => (true, Some("{}")),
            _ => (false, None),
        };
        self.matches(ty) && expected == (optional, fallback)
    }
}

impl Builder<'_> {
    pub(super) fn data_parameters(
        &mut self,
        slot: &mut Slot,
        owner: &Definition,
        member: Option<&Declaration>,
        action: Action,
        inputs: Inputs,
    ) -> Result<()> {
        let overloads = match action {
            Action::Get | Action::Set => {
                let m = member.context("missing data attribute")?;
                ensure!(
                    !m.is_static && m.kind == "attribute",
                    "invalid data attribute"
                );
                if action == Action::Get {
                    ensure!(inputs.is_empty(), "unexpected getter inputs");
                } else {
                    ensure!(
                        m.readonly == Some(false)
                            && inputs.len() == 1
                            && inputs[0].matches(&m.result),
                        "incompatible setter"
                    );
                }
                None
            }
            Action::Construct => Some(&owner.constructors),
            Action::Method if member.is_none() => {
                let key = self.plan.name(slot.member);
                let special = if key == "toString" {
                    "stringifier"
                } else {
                    "iterable"
                };
                ensure!(
                    owner.specials.iter().any(|item| item.kind == special),
                    "missing data special"
                );
                slot.required = inputs.len().try_into()?;
                None
            }
            Action::Method | Action::Static => {
                let m = member.context("missing operation")?;
                ensure!(
                    m.is_static == (action == Action::Static),
                    "wrong operation site"
                );
                Some(&m.overloads)
            }
        };
        let mut shorter = None;
        if let Some(overloads) = overloads {
            let mut matches = overloads.iter().filter(|s| {
                s.arguments.len() == inputs.len()
                    && s.arguments.iter().zip(inputs).all(|(a, p)| {
                        a.optionality != Optionality::Variadic
                            && p.accepts(
                                &a.ty,
                                a.optionality == Optionality::Optional,
                                a.default.as_deref(),
                            )
                    })
            });
            let s = matches.next().context("incompatible data arguments")?;
            ensure!(matches.next().is_none(), "ambiguous data arguments");
            slot.required = s.required_arguments.try_into()?;
            // Both the options signature and its positional overload must match.
            if let Some(Input::Publish(positional)) = inputs.first() {
                ensure!(
                    overloads.len() == 2
                        && overloads.iter().any(|alt| {
                            alt.arguments.len() == positional.len() + 1
                                && alt.required_arguments == 2
                                && alt.arguments[0].optionality == Optionality::Required
                                && Input::Serialize.matches(&alt.arguments[0].ty)
                                && alt.arguments[1..].iter().zip(*positional).all(|(a, p)| {
                                    a.optionality != Optionality::Variadic
                                        && p.accepts(
                                            &a.ty,
                                            a.optionality == Optionality::Optional,
                                            a.default.as_deref(),
                                        )
                                })
                        }),
                    "missing graph overload"
                );
            }
            // Only a trusted signature can opt in to an omitted argument.
            // A missing argument is distinct from an explicit JS undefined.
            if let Some(pos) = inputs.iter().position(|p| matches!(p, Input::Overload(_))) {
                ensure!(
                    pos + 1 == s.required_arguments
                        && overloads.iter().any(|short| {
                            short.arguments.len() == pos
                                && short.required_arguments == pos
                                && short.arguments.iter().zip(inputs).all(|(a, p)| {
                                    a.optionality == Optionality::Required
                                        && p.accepts(&a.ty, false, None)
                                })
                        }),
                    "missing shorter overload"
                );
                shorter = Some(pos);
                slot.required = pos.try_into()?;
            }
            for p in inputs {
                if let Input::WriteBack(name, _) = p {
                    ensure!(
                        s.return_type.as_ref().is_some_and(|t| named(t, name)),
                        "wrong result dictionary"
                    );
                }
            }
        }
        let mut roots = inputs
            .iter()
            .map(|&p| self.data_node(p, None))
            .collect::<Result<Vec<_>>>()?;
        if let Some(pos) = shorter {
            roots[pos].flags |= SHORT_OVERLOAD;
        }
        slot.first = self.plan.parameters.len().try_into()?;
        slot.count = roots.len().try_into()?;
        self.plan.parameters.extend(roots);
        Ok(())
    }

    pub(super) fn fields(
        &mut self,
        dict: &str,
        expected: &[(&str, Input)],
    ) -> Result<Vec<Parameter>> {
        self.dictionary_fields(dict, expected, false)
    }

    pub(super) fn dictionary_fields(
        &mut self,
        dict: &str,
        expected: &[(&str, Input)],
        subset: bool,
    ) -> Result<Vec<Parameter>> {
        let mut groups = vec![];
        let mut next = Some(dict);
        while let Some(name) = next {
            ensure!(groups.len() < 32, "invalid dictionary inheritance");
            let d = self
                .package
                .dictionary(name)
                .context("missing dictionary")?;
            let mut fields = d.members.iter().collect::<Vec<_>>();
            fields.sort_unstable_by_key(|f| &f.name);
            if subset {
                let selected = |name: &str| expected.iter().any(|(key, _)| *key == name);
                ensure!(
                    fields.iter().all(|f| !f.required || selected(&f.name)),
                    "unrecognized required field"
                );
                fields.retain(|f| selected(&f.name));
            }
            groups.push(fields);
            next = d.parent.as_deref();
        }
        let mut fields = groups.into_iter().rev().flatten();
        for &(key, p) in expected {
            let f = fields.next().context("missing dictionary field")?;
            ensure!(
                f.name == key
                    && (f.extended_attributes.is_empty()
                        || (subset
                            && f.extended_attributes
                                .iter()
                                .all(|a| a.starts_with("RuntimeEnabled="))))
                    && p.accepts(&f.ty, !f.required, f.default.as_deref()),
                "incompatible {dict}.{key}"
            );
        }
        ensure!(fields.next().is_none(), "unsupported dictionary fields");
        expected
            .iter()
            .map(|&(name, p)| {
                let mut field = self.data_node(p, None)?;
                field.name = self.offset(name)?;
                Ok(field)
            })
            .collect()
    }

    fn union_members(
        &mut self,
        options: &[Input],
        default: Option<&str>,
        out: &mut Vec<Parameter>,
    ) -> Result<()> {
        for &option in options {
            match option {
                Input::Union(nested) => self.union_members(nested, default, out)?,
                _ => out.push(self.data_node(option, default)?),
            }
        }
        Ok(())
    }

    fn data_node(&mut self, input: Input, default: Option<&str>) -> Result<Parameter> {
        use Input::*;
        let leaf = Parameter::leaf;
        Ok(match input {
            Optional(p, default) => {
                let mut node = self.data_node(*p, default)?;
                node.flags |= OPTIONAL;
                if default.is_none() && !matches!(p, Sequence(_)) {
                    node.flags |= MISSING;
                }
                node
            }
            AsAny(p) | Overload(p) => self.data_node(*p, default)?,
            Json => leaf(C::Json),
            Nullable(p) => {
                let mut node = self.data_node(*p, default.filter(|&d| d != "null"))?;
                node.flags |= NULLABLE;
                node
            }
            Text | ByteString | Short | Double | Float | UnrestrictedDouble | Unsigned
            | Integer | ClampedInteger => {
                let mut p = leaf(if matches!(input, ByteString) {
                    C::ByteString
                } else if matches!(input, Text) {
                    C::Text
                } else {
                    C::Number
                });
                p.flags |= match input {
                    Float => FINITE_FLOAT,
                    Double => FINITE_DOUBLE,
                    _ => 0,
                };
                if let Some(default) = default {
                    p.reserved_field = if matches!(input, Text | ByteString) {
                        self.offset(&serde_json::from_str::<String>(default)?)?
                    } else {
                        self.offset(default)?
                    };
                }
                p
            }
            Boolean => leaf(C::Boolean),
            SubsetDictionary(name, expected) => {
                let fields = self.dictionary_fields(name, expected, true)?;
                self.composite(C::Dictionary, fields)?
            }
            Dictionary(name, expected) => {
                let members = self.fields(name, expected)?;
                self.composite(C::Dictionary, members)?
            }
            Enum(name, names) => {
                let Some(Auxiliary::Enum { values, .. }) = self.package.auxiliary.get(name) else {
                    bail!("missing enum {name}")
                };
                ensure!(values == names, "unexpected {name} values");
                let fallback = default.map(serde_json::from_str::<String>).transpose()?;
                let mut choices = vec![];
                for value in names {
                    let mut choice = leaf(C::Text);
                    choice.name = self.offset(value)?;
                    if fallback.as_deref() == Some(*value) {
                        choice.flags |= OPTIONAL;
                    }
                    choices.push(choice);
                }
                self.composite(C::Enumeration, choices)?
            }
            Native(name) => {
                let mut p = leaf(C::Native);
                p.reserved_field = self.offset(name)?;
                p
            }
            Sequence(item) => {
                let child = self.data_node(*item, None)?;
                self.composite(C::Sequence, vec![child])?
            }
            ByteRecord => {
                self.composite(C::Record, vec![leaf(C::ByteString), leaf(C::ByteString)])?
            }
            StringRecord => self.composite(C::Record, vec![leaf(C::Text), leaf(C::Text)])?,
            Union(options) => {
                let mut choices = Vec::new();
                self.union_members(options, default, &mut choices)?;
                self.composite(C::Union, choices)?
            }
            Span => {
                // Chromium 145 accepts resizable buffers for [PassAsSpan].
                // Regular ArrayBuffer arguments (e.g. Blob parts) never do.
                let mut types = vec![leaf(C::ArrayBuffer), leaf(C::View)];
                if self.plan.version.starts_with("145.") {
                    for p in &mut types {
                        p.flags |= RESIZABLE;
                    }
                }
                self.composite(C::Union, types)?
            }
            Buffer => leaf(C::ArrayBuffer),
            View => leaf(C::View),
            WriteBack(result, keys) => {
                let d = self
                    .package
                    .dictionary(result)
                    .context("missing result dictionary")?;
                ensure!(
                    d.parent.is_none()
                        && d.members.len() == keys.len()
                        && d.members
                            .iter()
                            .zip(keys)
                            .all(|(f, k)| f.name == k && named(&f.ty, "unsigned long long")),
                    "unexpected result fields"
                );
                let mut fields = vec![];
                for name in keys {
                    let mut f = leaf(C::Number);
                    f.name = self.offset(name)?;
                    fields.push(f);
                }
                self.composite(C::WriteBack, fields)?
            }
            Callable => leaf(C::Callable),
            Serialize => leaf(C::Serialize),
            Publish(positional) => {
                let args = positional
                    .iter()
                    .map(|&p| self.data_node(p, None))
                    .collect::<Result<_>>()?;
                let mut node = self.composite(C::Serialize, args)?;
                node.flags |= EXTERNAL;
                node
            }
            Object => leaf(C::Object),
            AnyNull => leaf(C::AnyNull),
        })
    }
}
