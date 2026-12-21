//! Virtual keys use the same backing objects as the corresponding methods.
//! A null output is an existence check; it must not create a V8 wrapper.
use super::{Input, Kind, Output, Session, Value, guarded, tag};

enum Property<'a> {
    Index(u32),
    Name(&'a str),
}
fn get(s: &mut Session, handle: u64, key: Property<'_>, out: *mut Output) -> Option<()> {
    let state = &mut s.services;
    if !out.is_null() {
        state.graph.links.clear();
    }
    let mut reply = if let Some(list) = state.graph.collections.get_mut(&handle) {
        let id = match key {
            Property::Index(i) => list.item(&state.tree, i),
            Property::Name(name) => list.named(&state.tree, name),
        }?;
        if out.is_null() {
            return Some(());
        }
        s.output(Value::Node(id))?
    } else if out.is_null() {
        return match key {
            Property::Index(i) => {
                (f64::from(i) < s.style_keys(handle, false)?.number).then_some(())
            }
            Property::Name(name) => s.style_supports(handle, name).then_some(()),
        };
    } else {
        match key {
            Property::Index(i) => s.style_index(handle, i)?,
            Property::Name(name) => s.style_named(handle, name, None)?,
        }
    };
    s.finish_links(&mut reply)?;
    unsafe {
        out.write(reply);
    }
    Some(())
}
unsafe fn text(data: *const u16, len: usize) -> Option<String> {
    if len == 0 {
        return Some(String::new());
    }
    if data.is_null() || len > i32::MAX as usize {
        return None;
    }
    Some(String::from_utf16_lossy(unsafe {
        std::slice::from_raw_parts(data, len)
    }))
}
#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_index(
    s: &mut Session,
    handle: u64,
    index: u32,
    out: *mut Output,
) -> bool {
    guarded(|| get(s, handle, Property::Index(index), out))
}
#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_named(
    s: &mut Session,
    handle: u64,
    name: *const u16,
    len: usize,
    out: *mut Output,
) -> bool {
    guarded(|| {
        let name = unsafe { text(name, len) }?;
        get(s, handle, Property::Name(&name), out)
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
        let name = unsafe { text(name, len) }?;
        let value = match input.tag {
            tag::NULL => String::new(), // LegacyNullToEmptyString
            tag::TEXT => unsafe { text(input.ptr, input.len as usize) }?,
            _ => return None,
        };
        s.services.graph.links.clear();
        *out = s.style_named(handle, &name, Some(&value))?;
        s.finish_links(out)
    })
}
#[unsafe(no_mangle)]
extern "C" fn bindings_keys(s: &mut Session, handle: u64, names: bool, out: &mut Output) -> bool {
    guarded(|| {
        let state = &mut s.services;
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
