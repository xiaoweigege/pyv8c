//! Conversion is fixed by the linked signature. Each call receives a borrowed
//! snapshot only after all JS getters have finished. No JS or V8 handles here.
mod binary;
mod canvas;
mod encoding;
mod http;
pub(crate) mod network;
pub(crate) mod result;
mod svg;
mod transfer;
mod url;
pub(crate) mod xhr;

use crate::call::Session;
use crate::reply;
use pyv8c_web::{Action, Object, binary::Blob, exception::DomException};
use result::DataReply;
pub(crate) use result::Return;
use std::{ffi::c_void, slice};

// Trusted signatures describe domain inputs, not V8 argument positions.
// A ZIP can expose a member but cannot select arbitrary adapters or defaults.
#[derive(Clone, Copy)]
pub(crate) enum Input {
    Text,
    ByteString,
    ByteRecord,
    Short,
    Double,
    Float,
    UnrestrictedDouble,
    Unsigned,
    Json,
    Nullable(&'static Input),
    AsAny(&'static Input),
    SubsetDictionary(&'static str, &'static [(&'static str, Input)]),
    Boolean,
    Integer,
    ClampedInteger,
    Overload(&'static Input),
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
    Publish(Inputs),
    Object,
    AnyNull,
}

pub(crate) type Inputs = &'static [Input];
// Select the executor together with the trusted signature. Different domains
// can expose operations on the same global (e.g. Base64 and page requests).
#[derive(Copy, Clone)]
pub(crate) enum Domain {
    Canvas,
    Svg,
    Storage,
    Url,
    Binary,
    Clone,
    Publish,
    Worker,
    Messaging,
    Xhr,
    Http,
    Encoding,
}

pub(crate) fn link(owner: &str, key: &str, action: Action) -> Option<(Domain, Inputs)> {
    use Input::*;
    if action == Action::Method
        && let Some(signature) = transfer::signature(owner, key)
    {
        return Some(signature);
    }
    if owner == "Worker" && action == Action::Construct {
        return Some((
            Domain::Worker,
            &[
                Union(&[Text, Native("TrustedScriptURL")]),
                Dictionary(
                    "WorkerOptions",
                    &[
                        (
                            "credentials",
                            Optional(
                                &Enum("RequestCredentials", &["omit", "same-origin", "include"]),
                                Some(r#""same-origin""#),
                            ),
                        ),
                        ("name", Optional(&Text, Some(r#""""#))),
                        (
                            "type",
                            Optional(
                                &Enum("WorkerType", &["classic", "module"]),
                                Some(r#""classic""#),
                            ),
                        ),
                    ],
                ),
            ],
        ));
    }
    if matches!(
        owner,
        "MessageChannel"
            | "MessagePort"
            | "Worker"
            | "DedicatedWorkerGlobalScope"
            | "WorkerGlobalScope"
    ) && matches!(
        (owner, key, action),
        ("MessageChannel", "constructor", Action::Construct)
            | ("MessageChannel", "port1" | "port2", Action::Get)
            | ("MessagePort", "start" | "close", Action::Method)
            | ("Worker", "terminate", Action::Method)
            | (
                "DedicatedWorkerGlobalScope" | "WorkerGlobalScope",
                "close",
                Action::Method
            )
    ) {
        return Some((Domain::Messaging, &[]));
    }
    url::signature(owner, key, action)
        .map(|p| (Domain::Url, p))
        .or_else(|| canvas::signature(owner, key, action).map(|p| (Domain::Canvas, p)))
        .or_else(|| svg::signature(owner, key, action).map(|p| (Domain::Svg, p)))
        .or_else(|| crate::storage::signature(owner, key, action).map(|p| (Domain::Storage, p)))
        .or_else(|| binary::signature(owner, key, action).map(|p| (Domain::Binary, p)))
        .or_else(|| http::signature(owner, key, action).map(|p| (Domain::Http, p)))
        .or_else(|| encoding::signature(owner, key, action).map(|p| (Domain::Encoding, p)))
        .or_else(|| {
            (owner == "XMLHttpRequest")
                .then(|| xhr::signature(key, action))
                .flatten()
                .map(|p| (Domain::Xhr, p))
        })
}

pub(crate) enum Arg<'a> {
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
#[derive(Default, Clone, Copy)]
#[repr(C)]
pub(crate) struct DataObject {
    pub(crate) handle: u64,
    pub(crate) brand: u32,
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
        let action = plan.calls[index].action;
        let raw = if count == 0 {
            &[]
        } else {
            unsafe { slice::from_raw_parts(args, count) }
        };
        let args = raw
            .iter()
            .map(|v| unsafe { v.read() })
            .collect::<Option<smallvec::SmallVec<[_; 2]>>>()?;
        let crate::Target::Data(domain) = plan.calls[index].target else {
            return None;
        };
        let result = match domain {
            Domain::Clone | Domain::Publish => return None, // handled by the graph adapter
            Domain::Canvas => canvas::execute(session, key, action, receiver, &args),
            Domain::Svg => svg::execute(session, owner, key, action, receiver, &args),
            Domain::Storage => crate::storage::execute(session, owner, key, realm, receiver, &args),
            Domain::Worker => crate::messaging::create(session, realm, &args),
            Domain::Messaging => {
                crate::messaging::operation(session, owner, key, action, receiver, realm)
            }
            Domain::Url => url::execute(session, owner, key, action, receiver, realm, &args),
            Domain::Binary => binary::execute(session, owner, key, action, receiver, &args),
            Domain::Xhr => xhr::execute(session, key, action, receiver, realm, &args),
            Domain::Http => http::execute(session, owner, key, action, receiver, realm, &args),
            Domain::Encoding => encoding::execute(session, owner, key, action, receiver, &args),
        }?;
        result.lower(session, realm)
    })
}

pub(crate) fn publish(session: &mut Session, value: Object) -> Option<DataObject> {
    let brand = *session.plan.classes.get(value.interface())?;
    Some(DataObject {
        handle: session.insert(value),
        brand,
    })
}

#[unsafe(no_mangle)]
pub(crate) extern "C" fn bindings_is_native(
    session: &Session,
    handle: u64,
    interface_name: u32,
) -> bool {
    let Some((object, name)) = session
        .objects
        .get(&handle)
        .zip(session.plan.try_name(interface_name))
    else {
        return false;
    };
    // Node subtypes can be several IDL ancestors away from the required
    // interface. Use the same immutable brand chain as receiver validation.
    let plan = &session.plan;
    object.supports(name)
        || (session.is_node(handle)
            && plan
                .classes
                .get(object.interface())
                .zip(plan.classes.get(name))
                .is_some_and(|(&brand, &base)| plan.inherits(brand, base)))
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
