//! Indexed and named properties use the same collection as item()/namedItem().
//! A null output is an existence check; it must not create a V8 wrapper.
use super::{Kind, Output, Session, Value, guarded};

enum Property<'a> {
    Index(u32),
    Name(&'a str),
}
fn get(s: &mut Session, handle: u64, key: Property<'_>, out: *mut Output) -> Option<()> {
    let state = &mut s.services;
    let list = state.graph.collections.get_mut(&handle)?;
    let id = match key {
        Property::Index(i) => list.item(&state.tree, i),
        Property::Name(name) => list.named(&state.tree, name),
    };
    if out.is_null() {
        return id.map(|_| ());
    }
    state.graph.links.clear();
    let mut reply = s.output(id.map_or(Value::Null, Value::Node))?;
    s.finish_links(&mut reply)?;
    unsafe {
        out.write(reply);
    }
    Some(())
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
        if name.is_null() || len > i32::MAX as usize {
            return None;
        }
        let name = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(name, len) });
        get(s, handle, Property::Name(&name), out)
    })
}
#[unsafe(no_mangle)]
extern "C" fn bindings_keys(s: &mut Session, handle: u64, names: bool, out: &mut Output) -> bool {
    guarded(|| {
        let state = &mut s.services;
        let list = state.graph.collections.get_mut(&handle)?;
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
