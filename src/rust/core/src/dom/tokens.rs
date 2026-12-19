//! A live ordered set. The attribute is the only source of truth.
use super::{Dom, INVALID_CHARACTER, Result, SYNTAX, objects::View};
use crate::{WebOperation, WebResult as Value};
pub(super) const CLASS: &[u16] = &[99, 108, 97, 115, 115];
fn space(c: &u16) -> bool {
    matches!(*c, 9 | 10 | 12 | 13 | 32)
}
pub(super) fn collapse(s: &[u16]) -> Vec<u16> {
    s.split(space)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(&32)
}
fn validate(token: &[u16]) -> Result<()> {
    if token.is_empty() {
        return Err(SYNTAX);
    }
    if token.iter().any(space) {
        return Err(INVALID_CHARACTER);
    }
    Ok(())
}
impl Dom {
    pub(super) fn tokens(&mut self, id: u64, op: WebOperation<'_>) -> Result<Value> {
        use WebOperation::*;
        let root = self.object_root(id, View::ClassList)?;
        if let SetTokenValue(value) = op {
            self.set_attr(root, CLASS, Some(value))?;
            return Ok(Value::Undefined);
        }
        let raw = self.node(root)?.attrs.get("class");
        let text = raw.map_or(&[][..], Vec::as_slice);
        if matches!(op, TokenString | TokenValue) {
            return Ok(Value::String(text.to_vec()));
        }
        let mut set =
            indexmap::IndexSet::<&[u16]>::from_iter(text.split(space).filter(|s| !s.is_empty()));
        let add = matches!(op, TokenAdd(_));
        let result = match op {
            TokenLength => return Ok(Value::Integer(set.len() as i32)),
            TokenItem(i) => {
                return Ok(set
                    .get_index(i as usize)
                    .map_or(Value::Null, |s| Value::String(s.to_vec())));
            }
            TokenContains(t) => return Ok(Value::Boolean(set.contains(t))),
            TokenAdd(args) | TokenRemove(args) => {
                for t in args {
                    validate(t)?;
                    if add {
                        set.insert(t);
                    } else {
                        set.shift_remove(t);
                    }
                }
                Value::Undefined
            }
            TokenToggle(t, force) => {
                validate(t)?;
                let present = set.contains(t);
                if force == Some(present) {
                    return Ok(Value::Boolean(present));
                }
                if present {
                    set.shift_remove(t);
                } else {
                    set.insert(t);
                }
                Value::Boolean(!present)
            }
            TokenReplace(old, new) => {
                if old.is_empty() || new.is_empty() {
                    return Err(SYNTAX);
                }
                validate(old)?;
                validate(new)?;
                let Some((pos, _)) = set.shift_remove_full(old) else {
                    return Ok(Value::Boolean(false));
                };
                if set.get_index_of(new).is_none_or(|i| i >= pos) {
                    set.shift_insert(pos, new);
                }
                Value::Boolean(true)
            }
            _ => return Err(crate::error::ErrorCode::InvalidArgument as i32),
        };
        if raw.is_some() || !set.is_empty() {
            let value = set.into_iter().collect::<Vec<_>>().join(&32);
            self.set_attr(root, CLASS, Some(&value))?;
        }
        Ok(result)
    }
}
