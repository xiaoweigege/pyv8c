//! Compile the intersection of a trusted input signature and the archive's
//! IDL. V8 only traverses these immutable argument and dictionary trees.
use super::{
    ABSENT, Action, Builder, Conversion as C, Declaration, Definition, Optionality, Parameter,
    Slot, Type,
    parameters::{OPTIONAL, named},
};
use crate::data::{Input, Inputs};
use anyhow::{Context, Result, bail, ensure};
use pyv8c_idl::signature::Auxiliary;

const RESIZABLE: u32 = 16;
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
            Optional(p, _) => p.matches(ty),
            Text => named(ty, "USVString") || named(ty, "DOMString"),
            Boolean => named(ty, "boolean"),
            Integer => named(ty, "long long"),
            ClampedInteger => {
                ty.kind == "named"
                    && ty.name.as_deref() == Some("long long")
                    && ty.annotations == ["Clamp"]
            }
            Dictionary(name, _) | Native(name) | Enum(name, _) => named(ty, name),
            Sequence(item) => {
                ty.kind == "sequence"
                    && ty.annotations.is_empty()
                    && ty.inner.as_deref().is_some_and(|t| item.matches(t))
            }
            StringRecord => {
                ty.kind == "record"
                    && ty.annotations.is_empty()
                    && ty.key.as_deref().is_some_and(|t| Text.matches(t))
                    && ty.value.as_deref().is_some_and(|t| Text.matches(t))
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
            Serialize => named(ty, "any"),
            Object => named(ty, "object"),
            AnyNull => named(ty, "any"),
            Callable => false, // synthetic forEach, not an ordinary IDL overload
        }
    }
    fn accepts(self, ty: &Type, optional: bool, fallback: Option<&str>) -> bool {
        let expected = match self {
            Self::Optional(_, default) => (true, default),
            Self::Dictionary(..) => (true, Some("{}")),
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
            for p in inputs {
                if let Input::WriteBack(name, _) = p {
                    ensure!(
                        s.return_type.as_ref().is_some_and(|t| named(t, name)),
                        "wrong result dictionary"
                    );
                }
            }
        }
        let roots = inputs
            .iter()
            .map(|&p| self.data_node(p, None))
            .collect::<Result<Vec<_>>>()?;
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
            groups.push(fields);
            next = d.parent.as_deref();
        }
        let mut fields = groups.into_iter().rev().flatten();
        for &(key, p) in expected {
            let f = fields.next().context("missing dictionary field")?;
            ensure!(
                f.name == key
                    && f.extended_attributes.is_empty()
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

    fn data_node(&mut self, input: Input, default: Option<&str>) -> Result<Parameter> {
        use Input::*;
        let leaf = Parameter::leaf;
        Ok(match input {
            Optional(p, default) => {
                let mut node = self.data_node(*p, default)?;
                node.flags |= OPTIONAL;
                node
            }
            Text | Integer | ClampedInteger => {
                let mut p = leaf(if matches!(input, Text) {
                    C::Text
                } else {
                    C::Number
                });
                if let Some(default) = default {
                    p.reserved_field = if matches!(input, Text) {
                        self.offset(&serde_json::from_str::<String>(default)?)?
                    } else {
                        self.offset(default)?
                    };
                }
                p
            }
            Boolean => leaf(C::Boolean),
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
            StringRecord => self.composite(C::Record, vec![leaf(C::Text), leaf(C::Text)])?,
            Union(options) => {
                let choices = options
                    .iter()
                    .map(|&p| self.data_node(p, default))
                    .collect::<Result<_>>()?;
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
            Object => leaf(C::Object),
            AnyNull => leaf(C::AnyNull),
        })
    }
}
