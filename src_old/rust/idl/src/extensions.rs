//! Resolve explicit overrides against the same linked plan used to install the Realm.
use crate::{
    ResolvedPlan,
    view::{CallTarget, Fixed, Kind},
};
use anyhow::{Context, Result, ensure};
use serde::de::{Deserializer, MapAccess, Visitor};
use serde_json::Value;
use std::{collections::BTreeMap, ffi::CString};

impl Fixed {
    fn accepts(self, value: &Value) -> bool {
        let integer = |min: f64, max: f64| {
            value
                .as_f64()
                .is_some_and(|n| n.fract() == 0.0 && (min..=max).contains(&n))
        };
        match self {
            Self::String => value.is_string(),
            Self::Boolean => value.is_boolean(),
            Self::Int => integer(i32::MIN as f64, i32::MAX as f64),
            Self::Uint => integer(0.0, u32::MAX as f64),
            Self::SafeUint => integer(0.0, 9_007_199_254_740_991.0),
            Self::Number => value.as_f64().is_some_and(f64::is_finite),
            Self::Strings => value
                .as_array()
                .is_some_and(|a| a.iter().all(Value::is_string)),
            Self::None => false,
        }
    }
}

impl ResolvedPlan {
    fn extension_slot(&self, name: &str, action: &str) -> Option<(u32, Fixed)> {
        let (owner, key) = name.split_once('.')?;
        let text = |offset: u32| {
            std::ffi::CStr::from_bytes_until_nul(&self.strings[offset as usize..])
                .expect("linked string")
                .to_bytes()
        };
        let index = self
            .by_name
            .binary_search_by(|&id| text(self.interfaces[id as usize].name).cmp(owner.as_bytes()))
            .ok()?;
        let class = &self.interfaces[self.by_name[index] as usize];
        let first = class.first as usize;
        let mut rows = self.members[first..first + class.count as usize]
            .iter()
            .enumerate()
            .filter(|(_, m)| text(m.name) == key.as_bytes());
        let (offset, member) = rows.next()?;
        if rows.next().is_some() {
            return None;
        }
        let setter = match (action, member.kind) {
            ("method", Kind::Operation) | ("getter", Kind::Attribute) => false,
            ("setter", Kind::Attribute) => true,
            _ => return None,
        };
        let id = 2 * (class.first + offset as u32) + u32::from(setter);
        self.allows_override(id).then_some((id, member.fixed))
    }
    pub fn allows_override(&self, id: u32) -> bool {
        let Some(member) = self.members.get((id / 2) as usize) else {
            return false;
        };
        let setter = !id.is_multiple_of(2);
        let target = if setter {
            member.set_target
        } else {
            member.target
        };
        let code = if setter {
            member.setter
        } else {
            member.callback
        };
        matches!(target, CallTarget::Policy | CallTarget::PromisePolicy)
            || (target == CallTarget::Native && crate::OVERRIDABLE.contains(&code))
    }
    pub fn diagnostics(&self, counts: &BTreeMap<i32, u64>) -> Vec<u8> {
        let values = counts
            .iter()
            .filter_map(|(&id, &n)| self.diagnostic_name(id).map(|name| (name, n)))
            .collect::<BTreeMap<_, _>>();
        serde_json::to_vec(&values).expect("string keys with integer counts")
    }
    fn diagnostic_name(&self, id: i32) -> Option<String> {
        let text = |offset: u32| {
            std::ffi::CStr::from_bytes_until_nul(&self.strings[offset as usize..])
                .ok()?
                .to_str()
                .ok()
        };
        if id < 0 {
            return Some(format!(
                "{}.constructor",
                text(self.interfaces.get((!id) as usize)?.name)?
            ));
        }
        let index = id as u32 / 2;
        let member = self.members.get(index as usize)?;
        let interface = self
            .interfaces
            .iter()
            .find(|i| (i.first..i.first + u32::from(i.count)).contains(&index))?;
        let kind = if member.kind == Kind::Operation {
            "method"
        } else if id % 2 == 1 {
            "setter"
        } else {
            "getter"
        };
        Some(format!(
            "{}.{}.{kind}",
            text(interface.name)?,
            text(member.name)?
        ))
    }
    pub fn extension_id(&self, action: &str, name: &str) -> Result<u32> {
        ensure!(
            name.len() <= 1024 * 1024 && !name.contains(char::from(0)),
            "invalid IDL name"
        );
        self.extension_slot(name, action)
            .map(|(id, _)| id)
            .with_context(|| format!("unknown or protected {action}: {name}"))
    }

    pub fn fixed_values(&self, payload: &str) -> Result<BTreeMap<u32, CString>> {
        ensure!(
            payload.len() <= 1024 * 1024,
            "IDL configuration exceeds 1 MiB"
        );
        let mut json = serde_json::Deserializer::from_str(payload);
        let values = json.deserialize_map(FixedValues(self))?;
        json.end()?;
        Ok(values)
    }
}

// Read keys before constructing a JSON object so escaped duplicates cannot overwrite values.
struct FixedValues<'a>(&'a ResolvedPlan);
impl<'de> Visitor<'de> for FixedValues<'_> {
    type Value = BTreeMap<u32, CString>;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a JSON object with distinct IDL member names")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        use serde::de::Error;
        let mut pending = BTreeMap::new();
        while let Some(key) = map.next_key::<String>()? {
            let (id, kind) = self
                .0
                .extension_slot(&key, "getter")
                .ok_or_else(|| A::Error::custom(format!("unknown or protected getter: {key}")))?;
            if pending.contains_key(&id) {
                return Err(A::Error::custom("duplicate IDL member"));
            }
            let value: Value = map.next_value()?;
            if !kind.accepts(&value) {
                return Err(A::Error::custom(format!("unsupported IDL value: {key}")));
            }
            pending.insert(
                id,
                CString::new(value.to_string()).map_err(A::Error::custom)?,
            );
        }
        Ok(pending)
    }
}
