//! Promise tickets and live iterator cursors are owner-local. A resolver lives
//! only on the engine side. No Rust borrow survives an engine callback.
use super::{Args, Kind, Output, Session, reply};
use pyv8c_web::values::{self, Item, Mode};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Values {
    pending: HashMap<u64, Vec<u16>>,
    result: Vec<u16>,
}

impl Values {
    fn defer(&mut self, ticket: u64, text: Vec<u16>) -> Output {
        self.pending.insert(ticket, text);
        Output::new(Kind::Deferred, ticket)
    }
    fn string(&mut self, text: Vec<u16>) -> Output {
        self.result = text;
        Output {
            kind: Kind::Text,
            text: self.result.as_ptr(),
            length: self.result.len(),
            ..Default::default()
        }
    }
    fn complete(&mut self, ticket: u64) -> Option<Output> {
        let text = self.pending.remove(&ticket)?;
        Some(self.string(text))
    }
    pub(super) fn cancel(&mut self, ticket: u64) -> bool {
        self.pending.remove(&ticket).is_some()
    }
}

pub(super) fn execute(
    session: &mut Session,
    owner: &str,
    key: &str,
    args: &Args,
    text: &[u16],
) -> Option<Output> {
    if key == "constructor" {
        let object = if owner == "Blob" {
            values::blob(String::from_utf16_lossy(text).into_bytes())
        } else {
            values::params(text)
        };
        return Some(Output::new(Kind::Bind, session.insert(object)));
    }
    let object = session.objects.get_mut(&args.receiver)?;
    if !object.supports(owner) {
        return None;
    }
    Some(match (owner, key) {
        ("Blob", "size") => Output::new(Kind::Integer, values::blob_size(object)? as u64),
        ("Blob", "text") => {
            let text = values::blob_text(object)?;
            let ticket = session.allocate_id();
            session.effects.values.defer(ticket, text)
        }
        (_, "size") => Output::new(Kind::Integer, values::size(object)? as u64),
        (_, "toString") => session
            .effects
            .values
            .string(values::serialize(object)?.encode_utf16().collect()),
        (_, "append" | "delete") => {
            let (name, value) = text.split_at_checked(args.argument as usize)?;
            let name = String::from_utf16_lossy(name);
            let value = (args.present != 0).then(|| String::from_utf16_lossy(value));
            if key == "append" {
                values::append(object, name, value?)?;
            } else {
                values::delete(object, &name, value.as_deref())?;
            }
            Output::default()
        }
        (_, "entries" | "keys" | "values") => {
            let mode = match key {
                "entries" => Mode::Entries,
                "keys" => Mode::Keys,
                _ => Mode::Values,
            };
            let iterator = values::cursor(mode);
            let mut out = Output::new(Kind::Iterator, 0);
            store_tag(&mut session.effects.values, iterator.interface(), &mut out);
            out.value = session.insert(iterator);
            out
        }
        _ => return None,
    })
}

fn store_tag(store: &mut Values, tag: &str, output: &mut Output) {
    let value = store.string(tag.encode_utf16().collect());
    output.text = value.text;
    output.length = value.length;
}

#[repr(C)]
#[derive(Default)]
struct Slice {
    data: *const u8,
    size: usize,
}
impl From<&str> for Slice {
    fn from(text: &str) -> Self {
        Self {
            data: text.as_ptr(),
            size: text.len(),
        }
    }
}
#[repr(C)]
#[derive(Default)]
struct Iteration {
    items: [Slice; 2],
    count: u32,
}
const _: () = assert!(size_of::<Iteration>() == 40);

#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_next(
    session: *mut Session,
    source: u64,
    cursor: u64,
    out: *mut Iteration,
) -> bool {
    reply(out, || {
        if source == cursor {
            return None;
        }
        let [source, cursor] = unsafe { session.as_mut() }?
            .objects
            .get_disjoint_mut([&source, &cursor]);
        Some(match values::next(source?, cursor?)? {
            Item::End => Iteration::default(),
            Item::Single(item) => Iteration {
                items: [item.into(), Slice::default()],
                count: 1,
            },
            Item::Pair(key, value) => Iteration {
                items: [key.into(), value.into()],
                count: 2,
            },
        })
    })
}
#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_complete(
    session: *mut Session,
    ticket: u64,
    out: *mut Output,
) -> bool {
    reply(out, || {
        unsafe { session.as_mut() }?.effects.values.complete(ticket)
    })
}
#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_cancel(session: *mut Session, ticket: u64) -> bool {
    unsafe { session.as_mut() }.is_some_and(|session| session.effects.values.cancel(ticket))
}

#[test]
fn canceled_and_already_consumed_tickets_are_not_reusable() {
    let mut store = Values::default();
    let canceled = store.defer(1, vec![1]).value;
    assert!(store.cancel(canceled));
    let current = store.defer(2, vec![2]).value;
    assert!(store.complete(canceled).is_none());
    assert!(store.complete(current).is_some());
    assert_eq!(store.result, [2]);
    assert!(store.complete(current).is_none());
    assert!(!store.cancel(current));
}
