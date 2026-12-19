use crate::view::Fixed;
use anyhow::{Result, ensure};
use serde::{Deserialize, de::IgnoredAny};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Definition {
    pub name: String,
    pub parent: Option<String>,
    pub kind: String,
    pub object: InterfaceObject,
    pub members: Vec<Declaration>,
    pub constructors: Vec<IgnoredAny>,
    #[serde(rename = "exposure")]
    _exposure: Vec<String>,
    #[serde(rename = "extended_attributes")]
    _extended_attributes: Vec<String>,
    pub properties: Vec<Property>,
    specials: Vec<IgnoredAny>,
    #[serde(rename = "includes")]
    _includes: IgnoredAny,
    #[serde(rename = "handlers")]
    _handlers: IgnoredAny,
}
#[derive(Debug, Deserialize)]
pub(crate) struct InterfaceObject {
    pub shape: String,
    pub length: Option<u32>,
    pub prototype_flags: Option<u8>,
    pub global_flags: Option<u8>,
}
#[derive(Debug, Deserialize)]
pub(crate) struct Declaration {
    pub name: String,
    pub kind: String,
    #[serde(rename = "type", default)]
    pub result: Type,
    pub value: Option<String>,
    #[serde(rename = "exposure")]
    _exposure: Vec<String>,
    pub extended_attributes: Vec<String>,
}
#[derive(Debug, Default, Deserialize)]
pub(crate) struct Type {
    pub kind: String,
    pub name: Option<String>,
    pub inner: Option<Box<Type>>,
}
impl Type {
    pub fn fixed(&self) -> Fixed {
        if self.kind == "frozen_array"
            && self.inner.as_ref().and_then(|inner| inner.name.as_deref()) == Some("DOMString")
        {
            return Fixed::Strings;
        }
        match self.name.as_deref() {
            Some("DOMString" | "USVString") => Fixed::String,
            Some("boolean") => Fixed::Boolean,
            Some("long") => Fixed::Int,
            Some("unsigned long") => Fixed::Uint,
            Some("unsigned long long") => Fixed::SafeUint,
            Some("double" | "float") => Fixed::Number,
            _ => Fixed::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Install {
    Accessor,
    Method,
    Constant,
    Constructor,
    ArrayIntrinsic,
    Alias,
    Unscopables,
    ToStringTag,
    ObjectIntrinsic,
    Undefined,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Site {
    Interface,
    Prototype,
    Instance,
}
#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub(crate) enum Key {
    Name(String),
    Symbol { symbol: String },
}
impl Key {
    pub fn reflected(&self) -> std::borrow::Cow<'_, str> {
        match self {
            Self::Name(s) => s.into(),
            Self::Symbol { symbol } => format!("Symbol(Symbol.{symbol})").into(),
        }
    }
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Property {
    pub key: Key,
    pub site: Site,
    pub install: Install,
    pub world: String,
    phase: String,
    pub flags: u8,
    pub member: Option<usize>,
    special: Option<usize>,
    pub getter: Option<bool>,
    pub setter: Option<bool>,
    pub length: Option<u32>,
    pub function_name: Option<String>,
    pub alias_of: Option<String>,
    #[serde(default)]
    pub promise: bool,
    #[serde(default)]
    pub unscopable: bool,
    #[serde(rename = "access")]
    _access: Option<IgnoredAny>,
}
impl Property {
    pub fn same_install(&self, other: &Self) -> bool {
        self.phase != other.phase
            && self.world == other.world
            && self.install == other.install
            && self.member == other.member
            && self.special == other.special
            && self.flags == other.flags
            && self.getter == other.getter
            && self.setter == other.setter
            && self.length == other.length
            && self.function_name == other.function_name
            && self.alias_of == other.alias_of
            && self.promise == other.promise
            && self.unscopable == other.unscopable
    }
}
pub(crate) type Candidates<'a> =
    std::collections::HashMap<(Site, std::borrow::Cow<'a, str>), &'a Property>;

impl Definition {
    pub(crate) fn candidates(&self) -> Result<Candidates<'_>> {
        let mut candidates = Candidates::with_capacity(self.properties.len());
        for p in &self.properties {
            if p.world == "nonmainworlds" {
                continue;
            }
            let key = (p.site, p.key.reflected());
            if let Some(prior) = candidates.insert(key, p) {
                ensure!(
                    prior.same_install(p),
                    "conflicting candidates {}.{:?}",
                    self.name,
                    p.key
                );
            }
        }
        Ok(candidates)
    }

    pub fn validate(&self) -> Result<()> {
        use Install::*;
        ensure!(
            matches!(
                (self.kind.as_str(), self.object.shape.as_str()),
                ("interface", "constructor" | "prototype_only")
                    | ("namespace", "namespace")
                    | ("callback_interface", "no_prototype" | "none")
                    | ("mixin", "none")
            ),
            "invalid shape"
        );
        for p in &self.properties {
            ensure!(
                p.flags <= 7
                    && matches!(
                        p.world.as_str(),
                        "mainworld" | "nonmainworlds" | "allworlds"
                    )
                    && matches!(p.phase.as_str(), "template" | "template_late" | "object"),
                "invalid descriptor"
            );
            ensure!(
                p.special
                    .is_none_or(|i| i < self.specials.len() && p.member.is_none()),
                "invalid special reference"
            );
            if let Some(i) = p.member {
                let m = self
                    .members
                    .get(i)
                    .ok_or_else(|| anyhow::anyhow!("invalid member reference"))?;
                ensure!(
                    matches!(&p.key,Key::Name(s) if *s==m.name)
                        && matches!(
                            (p.install, m.kind.as_str()),
                            (Accessor, "attribute")
                                | (Method, "operation")
                                | (Constant, "constant")
                        ),
                    "declaration mismatch"
                );
            }
            let valid = match (&p.key, p.install) {
                (Key::Name(_), Accessor) => p.getter == Some(true) && p.setter.is_some(),
                (Key::Name(s), Method) => p.length.is_some() && p.function_name.as_ref() == Some(s),
                (Key::Name(_), Constant) => p.member.is_some(),
                (Key::Name(s), Constructor) => s == "constructor" && p.site == Site::Prototype,
                (Key::Name(s), ArrayIntrinsic) => {
                    p.site == Site::Prototype
                        && matches!(s.as_str(), "values" | "keys" | "entries" | "forEach")
                        && p.function_name.as_ref() == Some(s)
                        && p.length == Some(u32::from(s == "forEach"))
                }
                (Key::Symbol { symbol }, ArrayIntrinsic) => {
                    p.site == Site::Prototype
                        && symbol == "iterator"
                        && p.function_name.as_deref() == Some("values")
                        && p.length == Some(0)
                }
                (Key::Symbol { symbol }, Alias) => {
                    p.site == Site::Prototype
                        && matches!(symbol.as_str(), "iterator" | "asyncIterator")
                        && matches!(p.alias_of.as_deref(), Some("entries" | "values"))
                }
                (Key::Symbol { symbol }, ToStringTag) => symbol == "toStringTag",
                (Key::Symbol { symbol }, Unscopables) => {
                    symbol == "unscopables" && p.site == Site::Prototype
                }
                (Key::Name(s), ObjectIntrinsic) => {
                    s == "valueOf" && self.name == "Location" && p.site == Site::Instance
                }
                (Key::Symbol { symbol }, Undefined) => {
                    symbol == "toPrimitive" && self.name == "Location" && p.site == Site::Instance
                }
                _ => false,
            };
            ensure!(
                valid && (!p.promise || matches!(p.install, Accessor | Method)),
                "invalid property {:?}",
                p.key
            );
        }
        Ok(())
    }
}
