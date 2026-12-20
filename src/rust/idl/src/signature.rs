//! Web IDL declarations are package data, independent of the runtime's supported types.
use anyhow::{Result, ensure};
use serde::{Deserialize, Deserializer};

#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Type {
    pub kind: String,
    #[serde(default)]
    pub annotations: Vec<String>,
    #[serde(default, deserialize_with = "type_name")]
    pub name: Option<String>,
    pub inner: Option<Box<Type>>,
    #[serde(default)]
    pub members: Vec<Type>,
    pub key: Option<Box<Type>>,
    pub value: Option<Box<Type>>,
}

// Some Chromium databases repeat this modifier on the named type. The
// authoritative optionality belongs to the argument or dictionary member.
fn type_name<'de, D: Deserializer<'de>>(input: D) -> Result<Option<String>, D::Error> {
    let mut name = String::deserialize(input)?;
    if name.starts_with("optional ") {
        name.drain(.."optional ".len());
    }
    // Keep the machine-readable annotations on Type; the spelling in
    // the name is redundant and would break lookup by base IDL type.
    if name.starts_with('[')
        && let Some(end) = name.find("] ")
    {
        name.drain(..end + 2);
    }
    if name.is_empty() {
        return Err(serde::de::Error::custom("empty IDL type"));
    }
    Ok(Some(name))
}

#[derive(Debug, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Optionality {
    Required,
    Optional,
    Variadic,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Argument {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: Type,
    pub optionality: Optionality,
    pub default: Option<String>,
    pub extended_attributes: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signature {
    pub arguments: Vec<Argument>,
    pub required_arguments: usize,
    pub return_type: Option<Type>,
    #[serde(default)]
    pub exposure: Vec<String>,
    #[serde(default)]
    pub extended_attributes: Vec<String>,
}

impl Signature {
    pub(crate) fn validate(&self, returns: bool) -> Result<()> {
        let required = self
            .arguments
            .iter()
            .filter(|arg| arg.optionality == Optionality::Required)
            .count();
        ensure!(
            self.return_type.is_some() == returns && self.required_arguments == required,
            "inconsistent IDL signature"
        );
        for (i, argument) in self.arguments.iter().enumerate() {
            ensure!(
                argument.optionality != Optionality::Variadic || i + 1 == self.arguments.len(),
                "variadic argument before end of signature"
            );
        }
        Ok(())
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: Type,
    pub default: Option<String>,
    pub required: bool,
    pub extended_attributes: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dictionary {
    pub name: String,
    pub parent: Option<String>,
    pub members: Vec<Field>,
    pub extended_attributes: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Auxiliary {
    Dictionary(Dictionary),
    Enum {
        name: String,
        values: Vec<String>,
        extended_attributes: Vec<String>,
    },
    Typedef {
        name: String,
        #[serde(rename = "type")]
        ty: Type,
        extended_attributes: Vec<String>,
    },
    CallbackFunction {
        name: String,
        signatures: Vec<Signature>,
        extended_attributes: Vec<String>,
    },
    ObservableArray {
        name: String,
        element_type: Type,
        extended_attributes: Vec<String>,
    },
}

impl Auxiliary {
    pub fn name(&self) -> &str {
        match self {
            Self::Dictionary(d) => &d.name,
            Self::Enum { name, .. }
            | Self::Typedef { name, .. }
            | Self::CallbackFunction { name, .. }
            | Self::ObservableArray { name, .. } => name,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Special {
    pub kind: String,
    pub default_iterator: Option<String>,
    pub key_type: Option<Type>,
    pub value_type: Option<Type>,
    pub extended_attributes: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Handler {
    pub kind: String,
    pub site: crate::definition::Site,
    pub access_check: bool,
    pub operations: Vec<String>,
    pub flags: Vec<String>,
}
