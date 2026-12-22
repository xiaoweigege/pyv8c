//! Virtual keys use the same backing objects as the corresponding methods.
//! An existence check returns exceptions but never allocates a value wrapper.
use super::{DomException, Input, Kind, Output, Session, Value, guarded, tag};
use pyv8c_web::storage::Storage;

enum Property<'a> {
    Index(u32),
    Name(&'a [u16]),
}
fn revoked(s: &mut Session, handle: u64, out: &mut Output) -> Option<bool> {
    if !s.objects.get(&handle).is_some_and(Storage::revoked) {
        return Some(false);
    }
    *out = s.output(Value::Throw(DomException::new(
        crate::storage::UNAVAILABLE.into(),
        "SecurityError".into(),
    )))?;
    Some(true)
}
fn get(
    s: &mut Session,
    handle: u64,
    key: Property<'_>,
    read: bool,
    out: &mut Output,
) -> Option<()> {
    if revoked(s, handle, out)? {
        return Some(());
    }
    let state = &mut s.services;
    if read {
        state.graph.links.clear();
    }
    let mut reply = if let Some(area) = s.objects.get(&handle).and_then(Storage::area) {
        let index;
        let units = match key {
            Property::Index(i) => {
                index = i.to_string().encode_utf16().collect::<Vec<_>>();
                &index
            }
            Property::Name(name) => name,
        };
        let text = area.get(units)?;
        if !read {
            return Some(());
        }
        state.output.clear();
        state.output.extend_from_slice(text);
        Output {
            kind: Kind::String,
            ptr: state.output.as_ptr(),
            len: state.output.len(),
            ..Default::default()
        }
    } else if let Some(list) = state.graph.collections.get_mut(&handle) {
        let id = match key {
            Property::Index(i) => list.item(&state.tree, i),
            Property::Name(name) => list.named(&state.tree, &String::from_utf16_lossy(name)),
        }?;
        if !read {
            return Some(());
        }
        s.output(Value::Node(id))?
    } else if !read {
        return match key {
            Property::Index(i) => {
                (f64::from(i) < s.style_keys(handle, false)?.number).then_some(())
            }
            Property::Name(name) => s
                .style_supports(handle, &String::from_utf16_lossy(name))
                .then_some(()),
        };
    } else {
        match key {
            Property::Index(i) => s.style_index(handle, i)?,
            Property::Name(name) => s.style_named(handle, &String::from_utf16_lossy(name), None)?,
        }
    };
    s.finish_links(&mut reply)?;
    *out = reply;
    Some(())
}
unsafe fn units<'a>(data: *const u16, len: usize) -> Option<&'a [u16]> {
    if len == 0 {
        return Some(&[]);
    }
    if data.is_null() || len > i32::MAX as usize {
        return None;
    }
    Some(unsafe { std::slice::from_raw_parts(data, len) })
}
#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_index(
    s: &mut Session,
    handle: u64,
    index: u32,
    read: bool,
    out: &mut Output,
) -> bool {
    guarded(|| get(s, handle, Property::Index(index), read, out))
}
#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_named(
    s: &mut Session,
    handle: u64,
    name: *const u16,
    len: usize,
    read: bool,
    out: &mut Output,
) -> bool {
    guarded(|| {
        let name = unsafe { units(name, len) }?;
        get(s, handle, Property::Name(name), read, out)
    })
}
#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_set_named(
    s: &mut Session,
    handle: u64,
    name: *const u16,
    len: usize,
    input: &Input,
    out: &mut Output,
) -> bool {
    guarded(|| {
        let name = unsafe { units(name, len) }?;
        if revoked(s, handle, out)? {
            return Some(());
        }
        let stored = if let Some(mut area) = s.objects.get(&handle).and_then(Storage::area) {
            Some(match input.tag {
                tag::MISSING => {
                    area.remove(name);
                    true
                }
                tag::NULL => area.set(name, &[b'n' as u16, b'u' as u16, b'l' as u16, b'l' as u16]),
                tag::TEXT => area.set(name, unsafe { units(input.ptr, input.len as usize) }?),
                _ => return None,
            })
        } else {
            None
        };
        if let Some(ok) = stored {
            *out = if ok {
                Output::default()
            } else {
                s.output(Value::Throw(DomException::new(
                    crate::storage::QUOTA_ERROR.into(),
                    "QuotaExceededError".into(),
                )))?
            };
            return Some(());
        }
        let name = String::from_utf16_lossy(name);
        let value = match input.tag {
            tag::NULL => String::new(), // LegacyNullToEmptyString
            tag::TEXT => String::from_utf16_lossy(unsafe { units(input.ptr, input.len as usize) }?),
            _ => return None,
        };
        s.services.graph.links.clear();
        *out = s.style_named(handle, &name, Some(&value))?;
        s.finish_links(out)
    })
}
// Encode the array directly in UTF-16 so even lone surrogates round-trip
// through V8's JSON parser without a lossy conversion through Rust String.
fn storage_keys<'a>(keys: impl Iterator<Item = &'a [u16]>, buf: &mut Vec<u16>) {
    buf.clear();
    buf.push(b'[' as u16);
    for (i, key) in keys.enumerate() {
        if i != 0 {
            buf.push(b',' as u16);
        }
        buf.push(b'"' as u16);
        for &ch in key {
            match ch {
                0..=31 => buf.extend(format!("\\u{ch:04x}").encode_utf16()),
                34 | 92 => {
                    buf.push(b'\\' as u16);
                    buf.push(ch);
                }
                _ => buf.push(ch),
            }
        }
        buf.push(b'"' as u16);
    }
    buf.push(b']' as u16);
}

#[unsafe(no_mangle)]
extern "C" fn bindings_keys(s: &mut Session, handle: u64, names: bool, out: &mut Output) -> bool {
    guarded(|| {
        if revoked(s, handle, out)? {
            return Some(());
        }
        let state = &mut s.services;
        if let Some(area) = s.objects.get(&handle).and_then(Storage::area) {
            *out = if names {
                storage_keys(area.keys(), &mut state.output);
                Output {
                    kind: Kind::FrozenArray,
                    ptr: state.output.as_ptr(),
                    len: state.output.len(),
                    ..Default::default()
                }
            } else {
                Output {
                    kind: Kind::Number,
                    number: 0.,
                    ..Default::default()
                }
            };
            return Some(());
        }
        let Some(list) = state.graph.collections.get_mut(&handle) else {
            *out = s.style_keys(handle, names)?;
            return Some(());
        };
        *out = if names {
            let json = serde_json::to_string(&list.names(&state.tree)).ok()?;
            state.output.clear();
            state.output.extend(json.encode_utf16());
            Output {
                kind: Kind::FrozenArray,
                ptr: state.output.as_ptr(),
                len: state.output.len(),
                ..Default::default()
            }
        } else {
            Output {
                kind: Kind::Number,
                number: list.members(&state.tree).len() as f64,
                ..Default::default()
            }
        };
        Some(())
    })
}
