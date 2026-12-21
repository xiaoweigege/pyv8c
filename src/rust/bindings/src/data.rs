//! Conversion is fixed by the linked signature. Each call receives a borrowed
//! snapshot only after all JS getters have finished. No JS or V8 handles here.
mod binary;
mod encoding;
mod result;
mod url;

use crate::call::Session;
use crate::reply;
use pyv8c_web::{Action, Object, binary::Blob, exception::DomException};
use result::{DataReply, Return};
use std::{
    collections::HashMap,
    ffi::{CStr, c_char, c_void},
    slice,
};

#[derive(Clone, Copy)]
#[repr(u32)]
pub(crate) enum Input {
    Empty,
    Text,
    TwoTexts,
    OptionalSecond,
    Params,
    ForEach,
    OptionalText,
    Blob,
    File,
    Slice,
    Decoder,
    Decode,
    EncodeInto,
    Clone,
    Wrapped,
}
impl Input {
    pub(crate) fn required(self) -> u32 {
        match self {
            Self::Text | Self::OptionalSecond | Self::ForEach | Self::Clone | Self::Wrapped => 1,
            Self::TwoTexts | Self::File | Self::EncodeInto => 2,
            _ => 0,
        }
    }
}

pub(crate) fn signature(owner: &str, key: &str, action: Action) -> Option<Input> {
    match owner {
        "URL" | "URLSearchParams" => url::signature(owner, key, action),
        "Blob" | "File" => binary::signature(owner, key, action),
        "Window" if key == "structuredClone" && action == Action::Method => Some(Input::Clone),
        _ => encoding::signature(owner, key, action),
    }
}

enum Arg<'a> {
    Missing,
    Text(&'a [u16]),
    Bytes(&'a [u8]),
    Handle(u64),
    Number(f64),
    Boolean(bool),
    Pairs,
}
#[repr(C)]
struct DataArg {
    tag: u32,
    size: u32,
    payload: u64,
    data: *const c_void,
}
#[derive(Default)]
#[repr(C)]
struct DataObject {
    handle: u64,
    brand: u32,
}
const _: () = assert!(size_of::<DataArg>() == 24 && size_of::<DataObject>() == 16);

impl DataArg {
    unsafe fn read(&self) -> Option<Arg<'_>> {
        let n = self.size as usize;
        if n != 0 && self.data.is_null() {
            return None;
        }
        Some(match self.tag {
            0 => Arg::Missing,
            1 => Arg::Text(if n == 0 {
                &[]
            } else {
                unsafe { slice::from_raw_parts(self.data.cast(), n) }
            }),
            2 => Arg::Bytes(if n == 0 {
                &[]
            } else {
                unsafe { slice::from_raw_parts(self.data.cast(), n) }
            }),
            3 => Arg::Handle(self.payload),
            4 => Arg::Number(f64::from_bits(self.payload)),
            5 => Arg::Boolean(self.payload != 0),
            6 => Arg::Pairs,
            _ => return None,
        })
    }
}

#[derive(Default)]
pub(crate) struct State {
    pending: HashMap<u64, (u32, result::Read)>,
}
impl State {
    pub(crate) fn retire(&mut self, realm: u32) {
        self.pending.retain(|_, (owner, _)| *owner != realm);
    }
    fn take(&mut self, ticket: u64) -> Option<result::Read> {
        self.pending.remove(&ticket).map(|(_, read)| read)
    }
    pub(crate) fn cancel(&mut self, id: u64) {
        self.pending.remove(&id);
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_data(
    session: *mut Session,
    slot: u32,
    realm: u32,
    receiver: u64,
    args: *const DataArg,
    count: usize,
    out: *mut DataReply,
) -> bool {
    reply(out, || {
        let session = unsafe { session.as_mut() }?;
        let plan = session.plan.clone();
        let index = slot as usize;
        let row = plan.slots.get(index)?;
        if row.kind != crate::plan::DATA
            || count > u32::MAX as usize
            || (count != 0 && args.is_null())
        {
            return None;
        }
        let owner = plan.name(plan.interfaces.get(row.owner as usize)?.name);
        let key = plan.name(row.member);
        let action = plan.actions[index];
        let raw = if count == 0 {
            &[]
        } else {
            unsafe { slice::from_raw_parts(args, count) }
        };
        let args = raw
            .iter()
            .map(|v| unsafe { v.read() })
            .collect::<Option<Vec<_>>>()?;
        let result = match owner {
            "URL" | "URLSearchParams" => {
                url::execute(session, owner, key, action, receiver, realm, &args)
            }
            "Blob" | "File" => binary::execute(session, owner, key, action, receiver, &args),
            _ => encoding::execute(session, owner, key, action, receiver, &args),
        }?;
        result.lower(session, realm)
    })
}

#[unsafe(no_mangle)]
extern "C" fn bindings_cancel_reads(session: &mut Session, realm: u32) {
    session.data.retire(realm);
}

#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_complete(
    session: *mut Session,
    ticket: u64,
    out: *mut DataReply,
) -> bool {
    reply(out, || {
        let session = unsafe { session.as_mut() }?;
        Some(session.data.take(ticket)?.complete())
    })
}

fn publish(session: &mut Session, value: Object) -> Option<DataObject> {
    let brand = *session.plan.classes.get(value.interface())?;
    Some(DataObject {
        handle: session.insert(value),
        brand,
    })
}

#[unsafe(no_mangle)]
extern "C" fn bindings_is_blob(session: &Session, handle: u64) -> bool {
    session.objects.get(&handle).and_then(Blob::get).is_some()
}

#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_clone_object(
    session: *mut Session,
    source: u64,
    out: *mut DataObject,
) -> bool {
    reply(out, || {
        let session = unsafe { session.as_mut() }?;
        let object = session.objects.get(&source)?.structured_clone()?;
        publish(session, object)
    })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_data_exception(
    session: *mut Session,
    name: *const c_char,
    message: *const c_char,
) -> DataObject {
    let mut result = DataObject::default();
    reply(&mut result, || {
        let session = unsafe { session.as_mut() }?;
        let text = |s: *const c_char| {
            (!s.is_null()).then(|| unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned())
        };
        let object = DomException::new(text(message)?, text(name)?).into_object();
        publish(session, object)
    });
    result
}

#[test]
fn canceled_and_already_consumed_tickets_are_not_reusable() {
    use result::Read;
    let mut state = State::default();
    let blob = pyv8c_web::binary::BlobBuilder::new(false).finish(&[], None);
    state.pending.insert(1, (7, Read::Text(blob.clone())));
    state.pending.insert(2, (7, Read::Buffer(blob.clone())));
    state.pending.insert(3, (8, Read::Bytes(blob)));
    state.cancel(1);
    assert!(state.take(1).is_none());
    state.retire(7);
    assert!(state.take(2).is_none());
    assert!(matches!(state.take(3), Some(Read::Bytes(_))));
    assert!(state.take(3).is_none());
}
