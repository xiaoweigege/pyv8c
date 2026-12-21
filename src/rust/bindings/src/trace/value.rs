//! Borrowed V8 previews. Only passive snapshots may survive the call.
use super::Plan;
use serde::Serialize;

#[repr(C)]
pub(super) struct RawValue {
    kind: u32,
    brand: u32,
    object: u64,
    number: f64,
    text: *const u16,
    length: usize,
}

// Keep numeric brands and handles in the hot path. Resolve names when draining.
pub(super) enum Snapshot {
    Null,
    Boolean(bool),
    Number(f64),
    Text(String),
    Object(u32, u64),
    Tagged(&'static str, Option<String>),
}

#[derive(Serialize)]
#[serde(untagged)]
pub(super) enum Value<'a> {
    Null,
    Boolean(bool),
    Number(f64),
    Text(&'a str),
    Preview {
        #[serde(rename = "type")]
        kind: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        interface: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        value: Option<&'a str>,
    },
}

impl Snapshot {
    pub(super) fn view<'a>(&'a self, plan: &'a Plan) -> Value<'a> {
        match self {
            Self::Null => Value::Null,
            Self::Boolean(b) => Value::Boolean(*b),
            Self::Number(n) => Value::Number(*n),
            Self::Text(text) => Value::Text(text),
            Self::Object(brand, id) => Value::Preview {
                kind: "object",
                id: (*id != 0).then_some(*id),
                interface: plan
                    .interfaces
                    .get(*brand as usize)
                    .map(|row| plan.name(row.name)),
                value: None,
            },
            Self::Tagged(kind, value) => Value::Preview {
                kind,
                interface: None,
                id: None,
                value: value.as_deref(),
            },
        }
    }

    pub(super) fn bytes(&self) -> usize {
        match self {
            Self::Text(s) | Self::Tagged(_, Some(s)) => s.capacity(),
            _ => 0,
        }
    }
}

impl RawValue {
    fn text(&self) -> String {
        if self.length == 0 || self.text.is_null() {
            return String::new();
        }
        // The adapter bounds each UTF-16 span and keeps it alive until record returns.
        String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(self.text, self.length) })
    }

    pub(super) fn snapshot(&self) -> Snapshot {
        use Snapshot::*;
        let n = self.number;
        match self.kind {
            0 => Tagged("undefined", None),
            1 => Null,
            2 => Boolean(n != 0.0),
            3 if n.is_finite() => Number(n),
            3 => Tagged(
                "number",
                Some(
                    if n.is_nan() {
                        "NaN"
                    } else if n < 0.0 {
                        "-Infinity"
                    } else {
                        "Infinity"
                    }
                    .to_owned(),
                ),
            ),
            4 => Text(self.text()),
            5 => Object(self.brand, self.object),
            6 => Tagged("function", None),
            7 => Tagged("promise", None),
            8 => Tagged("symbol", Some(self.text())),
            9 => Tagged(
                "bigint",
                (n == 0.0).then(|| (self.object as i64).to_string()),
            ),
            10 => Tagged("error", (self.length > 0).then(|| self.text())),
            11 => Tagged("proxy", None),
            _ => Tagged("unknown", None),
        }
    }
}

#[repr(C)]
pub(super) struct Property {
    pub kind: u32,
    pub brand: u32,
    pub key: *const u16,
    pub length: usize,
}

#[repr(C)]
pub(super) struct Input {
    pub slot: u32,
    pub depth: u32,
    pub generation: u32,
    pub realm: u32,
    pub target: u32,
    pub flags: u32,
    pub script: *const u8,
    pub script_length: usize,
    pub receiver: RawValue,
    pub value: RawValue,
    pub error: RawValue,
    pub args: *const RawValue,
    pub count: usize,
    pub property: *const Property,
}

const _: () = assert!(size_of::<RawValue>() == 40 && size_of::<Property>() == 24);
const _: () = assert!(size_of::<Input>() == 184 && std::mem::offset_of!(Input, property) == 176);
