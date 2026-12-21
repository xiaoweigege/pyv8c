//! Iteration returns borrowed spans, consumed before any JS callbacks.
use crate::{call::Session, reply};
use pyv8c_web::values::{self, Item};

#[repr(C)]
#[derive(Default)]
pub(crate) struct Slice {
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
        let (source, cursor) = (source?, cursor?);
        let item =
            values::next(source, cursor).or_else(|| pyv8c_web::http::next(source, cursor))?;
        Some(match item {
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
