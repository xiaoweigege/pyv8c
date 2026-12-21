//! Conversion is fixed by the linked signature. Each call receives a borrowed
//! snapshot only after all JS getters have finished. No JS or V8 handles here.
mod binary;
mod encoding;
pub(crate) mod result;
mod transfer;
mod url;

use crate::call::Session;
use crate::reply;
use pyv8c_web::{Action, Object, binary::Blob, exception::DomException};
use result::{DataReply, Return};
use std::{ffi::c_void, slice};

// Trusted signatures describe domain inputs, not V8 argument positions.
// A ZIP can expose a member but cannot select arbitrary adapters or defaults.
#[derive(Clone, Copy)]
pub(crate) enum Input {
    Text,
    Boolean,
    Integer,
    ClampedInteger,
    Optional(&'static Input, Option<&'static str>),
    Dictionary(&'static str, &'static [(&'static str, Input)]),
    Enum(&'static str, &'static [&'static str]),
    Sequence(&'static Input),
    StringRecord,
    Union(&'static [Input]),
    Native(&'static str),
    Buffer,
    View,
    Span,
    WriteBack(&'static str, [&'static str; 2]),
    Callable,
    Serialize,
    Object,
    AnyNull,
}

pub(crate) type Inputs = &'static [Input];
pub(crate) fn signature(owner: &str, key: &str, action: Action) -> Option<Inputs> {
    use Input::*;
    match owner {
        "URL" | "URLSearchParams" => url::signature(owner, key, action),
        "Blob" | "File" => binary::signature(owner, key, action),
        "Window" if key == "structuredClone" && action == Action::Method => Some(&[
            Serialize,
            Dictionary(
                "StructuredSerializeOptions",
                &[("transfer", Optional(&Sequence(&Object), Some("[]")))],
            ),
        ]),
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
    Group(usize),
    Enum(u64),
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
            6 => Arg::Group(self.payload.try_into().ok()?),
            7 => Arg::Enum(self.payload),
            _ => return None,
        })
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

fn publish(session: &mut Session, value: Object) -> Option<DataObject> {
    let brand = *session.plan.classes.get(value.interface())?;
    Some(DataObject {
        handle: session.insert(value),
        brand,
    })
}

#[unsafe(no_mangle)]
extern "C" fn bindings_is_native(session: &Session, handle: u64, interface_name: u32) -> bool {
    session
        .objects
        .get(&handle)
        .zip(session.plan.try_name(interface_name))
        .is_some_and(|(o, name)| o.supports(name))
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
