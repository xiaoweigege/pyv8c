use super::commands::{EventField, ListenerOp};
// Only numeric identities cross the callback boundary. The dispatch cursor
// stays on the owner stack and never holds a State borrow across JS.
use super::{boundary, host_actions::View, output};
use crate::{
    Runtime,
    error::ErrorCode,
    events::{Invocation, Key, Kind, Target},
};
use std::ffi::c_void;
#[repr(C)]
pub struct Input {
    op: u32,
    flags: u32,
    realm: u64,
    node: u64,
    object: u64,
    identity: u64,
    name: View,
}
impl Input {
    fn target(&self) -> Target {
        if self.node != 0 {
            Target::Node(self.node)
        } else if self.object != 0 {
            Target::Object(self.object)
        } else {
            Target::Window(self.realm)
        }
    }
}
#[repr(C)]
pub struct Call {
    callback: u64,
    target: u64,
    current: u64,
    phase: u32,
    bubbles: u8,
    once: u8,
    handler: u8,
    reserved: u8,
}
const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    assert!(size_of::<Input>() == 56 && align_of::<Input>() == 8);
    assert!(offset_of!(Input, op) == 0 && offset_of!(Input, realm) == 8);
    assert!(offset_of!(Input, node) == 16 && offset_of!(Input, object) == 24);
    assert!(offset_of!(Input, identity) == 32 && offset_of!(Input, name) == 40);
    assert!(size_of::<Call>() == 32 && align_of::<Call>() == 8);
    assert!(offset_of!(Call, callback) == 0 && offset_of!(Call, target) == 8);
    assert!(offset_of!(Call, current) == 16 && offset_of!(Call, phase) == 24);
    assert!(offset_of!(Call, bubbles) == 28 && offset_of!(Call, reserved) == 31);
};
fn node(target: Target) -> u64 {
    match target {
        Target::Node(id) => id,
        _ => 0,
    }
}
impl From<Invocation> for Call {
    fn from(v: Invocation) -> Self {
        Self {
            callback: v.id.0,
            target: node(v.target),
            current: node(v.current),
            phase: v.phase,
            bubbles: v.bubbles.into(),
            once: v.once.into(),
            handler: v.handler.into(),
            reserved: 0,
        }
    }
}
unsafe fn kind(view: &View) -> Result<Kind, ErrorCode> {
    Kind::parse(std::str::from_utf8(unsafe { view.bytes()? }).map_err(|_| ErrorCode::NotSupported)?)
}
/// # Safety
/// Owner runtime, readable input and writable id. Name is borrowed for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_event_listener(
    rt: *mut Runtime,
    input: *const Input,
    out: *mut u64,
) -> i32 {
    unsafe {
        output(rt, out, false, |state| {
            let i = input.as_ref().ok_or(ErrorCode::InvalidArgument)?;
            let dom = state.dom_mut();
            let op = ListenerOp::try_from(i.op)?;
            if op == ListenerOp::ReleaseObject {
                dom.events.release_object(i.object);
                return Ok(0);
            }
            if dom.active_document(i.realm).is_none() {
                return Err(ErrorCode::StaleDocument);
            }
            if op == ListenerOp::CreateObject {
                return dom.events.object(i.realm);
            }
            let target = i.target();
            let kind = kind(&i.name)?;
            let key = Key::Function {
                identity: i.identity,
                capture: i.flags & 1 != 0,
            };
            let id = match op {
                ListenerOp::Add => Some(dom.events.add(target, kind, key, i.flags & 2 != 0)?),
                ListenerOp::Remove => dom.events.remove(target, kind, key),
                ListenerOp::GetHandler => dom.events.get(target, kind, Key::Handler),
                ListenerOp::SetHandler if i.identity == 0 => {
                    dom.events.remove(target, kind, Key::Handler)
                }
                ListenerOp::SetHandler => {
                    Some(dom.events.add(target, kind, Key::Handler, false)?)
                }
                _ => return Err(ErrorCode::InvalidArgument),
            };
            Ok(id.map_or(0, |id| id.0))
        })
    }
}
/// # Safety
/// Live owner runtime, non-overlapping writable count and capacity u64 slots.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_event_retired(
    rt: *mut Runtime,
    out: *mut u64,
    capacity: usize,
    count: *mut usize,
) -> i32 {
    if out.is_null() || capacity == 0 || capacity > isize::MAX as usize / 8 {
        return ErrorCode::InvalidArgument as i32;
    }
    unsafe {
        output(rt, count, false, |s| {
            let ids = &mut s.dom_mut().events.retired;
            let n = capacity.min(ids.len());
            for (index, id) in ids.drain(ids.len() - n..).enumerate() {
                out.add(index).write(id.0);
            }
            Ok(n)
        })
    }
}
type Invoke = unsafe extern "C" fn(*mut c_void, *const Call, *mut bool) -> u32;
/// # Safety
/// Synchronous owner-only invocation. The executor cannot retain the view,
/// destroy Runtime, or unwind. The executor may recursively dispatch events.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_event_dispatch(
    rt: *mut Runtime,
    input: *const Input,
    event: *mut Cell<EventState>,
    invoke: Option<Invoke>,
    data: *mut c_void,
) -> i32 {
    boundary(|| {
        let Some(i) = (unsafe { input.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        let (Some(rt), Some(invoke), Ok(kind)) =
            (unsafe { rt.as_ref() }, invoke, unsafe { kind(&i.name) })
        else {
            return ErrorCode::InvalidArgument as i32;
        };
        let Ok(op) = ListenerOp::try_from(i.op) else {
            return ErrorCode::InvalidArgument as i32;
        };
        let Some(event) = (unsafe { event.as_ref() }) else {
            return ErrorCode::InvalidArgument as i32;
        };
        use crate::events::DispatchMode;
        let mode = match op {
            ListenerOp::TrustedDispatch => DispatchMode::Notify(i.node),
            ListenerOp::Signal => DispatchMode::Signal(i.target()),
            ListenerOp::Dispatch => DispatchMode::Script(i.target()),
            _ => return ErrorCode::InvalidArgument as i32,
        };
        rt.dispatch_event(event, i.realm, mode, kind, |invocation| {
            let call = Call::from(invocation);
            let mut returned_false = false;
            match unsafe { invoke(data, &call, &mut returned_false) } {
                0 => Ok(returned_false),
                1 => Ok(false),
                2 => Err(ErrorCode::Closed),
                _ => Err(ErrorCode::Panic),
            }
        })
        .err()
        .unwrap_or(0)
    })
}

/// # Safety
/// The owner supplies a live, exclusively borrowed token initialized to zero.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_rejection_advance(token: *mut u32, signal: u32) -> u32 {
    use crate::events::rejection::{Phase, Signal};
    let signal = match signal {
        1 => Signal::Catch,
        2 => Signal::Checkpoint,
        3 => Signal::Notify,
        4 => Signal::Finish,
        5 => Signal::PostFailed,
        _ => Signal::Collect,
    };
    let token = unsafe { &mut *token };
    let mut phase = match *token {
        0 => Phase::Candidate,
        1 => Phase::Queued,
        2 => Phase::Dispatching,
        3 => Phase::Outstanding,
        4 => Phase::Handled,
        5 => Phase::HandledQueued,
        6 => Phase::DispatchHandled,
        _ => Phase::Done,
    };
    let action = phase.advance(signal);
    *token = phase as u32;
    action as u32
}

#[unsafe(no_mangle)]
pub extern "C" fn pyv8c_event_new(
    bubbles: bool,
    cancelable: bool,
    composed: bool,
    trusted: bool,
) -> *mut Cell<EventState> {
    Box::into_raw(Box::new(Cell::new(EventState {
        bubbles,
        cancelable,
        composed,
        trusted,
        ..Default::default()
    })))
}
use crate::events::EventState;
use std::cell::Cell;
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pyv8c_event_drop(s: *mut Cell<EventState>) {
    drop(unsafe { Box::from_raw(s) })
}
#[unsafe(no_mangle)]
pub extern "C" fn pyv8c_event_state(s: Option<&Cell<EventState>>, field: u32) -> u32 {
    use EventField::*;
    let (Some(s), Ok(field)) = (s, EventField::try_from(field)) else {
        return 0;
    };
    let cell = s;
    let mut s = cell.get();
    match field {
        Bubbles => return s.bubbles.into(),
        Cancelable => return s.cancelable.into(),
        Composed => return s.composed.into(),
        Trusted => return s.trusted.into(),
        Canceled => return s.canceled.into(),
        Phase => return s.phase,
        Prevent => {
            s.cancel(true, false, false);
            cell.set(s);
        }
    }
    0
}
