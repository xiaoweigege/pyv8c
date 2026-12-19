//! Synchronous, owner-only return view. Rust owns every byte, including on
//! conversion failure. No raw pointer is ever converted back into an owner.
use crate::{abi::commands::ResultTag as Tag, error::ErrorCode};
use pyv8c_idl::WebResult as Value;
use std::{
    ffi::c_void,
    mem::{align_of, offset_of, size_of},
};

pub type Sink = unsafe extern "C" fn(*mut c_void, *const Item, usize) -> i32;
#[repr(C)]
pub struct Item {
    tag: Tag,
    count: u32,
    bits: u64,
    text: *const u16,
}
const _: () = {
    assert!(size_of::<Item>() == 24 && align_of::<Item>() == 8);
    assert!(
        offset_of!(Item, count) == 4 && offset_of!(Item, bits) == 8 && offset_of!(Item, text) == 16
    );
};
fn count(n: usize) -> Result<u32, ErrorCode> {
    i32::try_from(n)
        .map(|v| v as u32)
        .map_err(|_| ErrorCode::Overflow)
}
impl Item {
    fn new(tag: Tag, bits: u64) -> Self {
        Self {
            tag,
            count: 0,
            bits,
            text: std::ptr::null(),
        }
    }
    fn string(text: &[u16]) -> Result<Self, ErrorCode> {
        Ok(Self {
            tag: Tag::String,
            count: count(text.len())?,
            bits: 0,
            text: text.as_ptr(),
        })
    }
    fn from_value(value: &Value) -> Result<Self, ErrorCode> {
        Ok(match value {
            Value::Undefined => Self::new(Tag::Undefined, 0),
            Value::Null => Self::new(Tag::Null, 0),
            Value::Boolean(v) => Self::new(Tag::Boolean, u64::from(*v)),
            Value::Integer(v) => Self::new(Tag::Number, f64::from(*v).to_bits()),
            Value::Number(v) => Self::new(Tag::Number, v.to_bits()),
            Value::Native(id) if *id != 0 => Self::new(Tag::Native, *id),
            Value::Native(_) | Value::Node(0) => return Err(ErrorCode::UnknownObject),
            Value::Node(id) => Self::new(Tag::Node, *id),
            Value::String(s) => return Self::string(s),
            Value::Array(a) => Self {
                count: count(a.len())?,
                ..Self::new(Tag::Array, 0)
            },
            Value::Object(o) => Self {
                count: count(o.len())?,
                ..Self::new(Tag::Object, 0)
            },
        })
    }
}
fn append(value: &Value, out: &mut Vec<Item>, depth: u32) -> Result<(), ErrorCode> {
    if depth > 64 {
        return Err(ErrorCode::Overflow);
    }
    out.push(Item::from_value(value)?);
    match value {
        Value::Array(items) => {
            for item in items {
                append(item, out, depth + 1)?;
            }
        }
        Value::Object(fields) => {
            for (name, item) in fields {
                out.push(Item::string(name)?);
                append(item, out, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}
pub(super) fn with_items<T>(
    value: &Value,
    consume: impl FnOnce(&[Item]) -> T,
) -> Result<T, ErrorCode> {
    let capacity = match value {
        Value::Array(items) => items.len() + 1,
        Value::Object(fields) => fields.len() * 2 + 1,
        _ => return Ok(consume(&[Item::from_value(value)?])),
    };
    let mut items = Vec::with_capacity(capacity);
    append(value, &mut items, 0)?;
    Ok(consume(&items))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_fields_and_early_failure_are_scoped() {
        let mut value = Value::Object(vec![(
            vec![0xd800],
            Value::Array(vec![Value::Node(7), Value::Number(-0.0), Value::Null]),
        )]);
        assert_eq!(
            with_items(&value, |items| {
                assert_eq!(
                    items.iter().map(|i| i.tag).collect::<Vec<_>>(),
                    [
                        Tag::Object,
                        Tag::String,
                        Tag::Array,
                        Tag::Node,
                        Tag::Number,
                        Tag::Null
                    ]
                );
                assert_eq!(items[2].count, 3);
                assert_eq!(items[3].bits, 7);
                assert_eq!(items[4].bits, (-0.0f64).to_bits());
                71
            }),
            Ok(71)
        );
        for _ in 0..65 {
            value = Value::Array(vec![value]);
        }
        assert_eq!(
            with_items(&value, |_| panic!("partial result")),
            Err::<(), _>(ErrorCode::Overflow)
        );
        assert!(!Value::Array(vec![Value::Null]).matches(pyv8c_idl::WebType::NodeArray));
    }
}
