//! V8 reports object identity and buffer state. No session borrow survives a
//! serializer callback. In particular, a nested transfer can invalidate the
//! original list between preparation and reading the backing stores.
use super::{DataReply, DomException, Return, Session, publish, reply};
use std::slice;

const PREPARE: u32 = 0;
const SERIALIZED: u32 = 1;
const SHARED: u32 = 2;
const WASM: u32 = 3;
const FAILED: u32 = 4;

const DUPLICATE: u32 = 1;
const OTHER: u32 = 2;
const DETACHED: u32 = 4;
const FIXED: u32 = 8;

fn policy(stage: u32, facts: u32) -> Return {
    let error = |msg| Return::Exception("DataCloneError", msg);
    match stage {
        PREPARE if facts & DUPLICATE != 0 => error("Duplicate transferable"),
        PREPARE if facts & OTHER != 0 => error("Object is not transferable"),
        // Do not reject a detached buffer until the graph has been serialized.
        // Exceptions from getters take precedence over this check.
        SERIALIZED if facts & DETACHED != 0 => error("ArrayBuffer is already detached"),
        SERIALIZED if facts & FIXED != 0 => Return::TypeError("ArrayBuffer is not detachable"),
        PREPARE | SERIALIZED | WASM => Return::Undefined,
        // No cross-origin isolated agent is currently exposed.
        SHARED => error("SharedArrayBuffer requires cross-origin isolation"),
        _ => error("Value could not be cloned"),
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_clone_step(
    session: &mut Session,
    stage: u32,
    facts: u32,
    reason: *const u8,
    length: usize,
    out: *mut DataReply,
) -> bool {
    reply(out, || {
        let action = if stage == FAILED && length != 0 && !reason.is_null() {
            let reason = String::from_utf8_lossy(unsafe { slice::from_raw_parts(reason, length) })
                .into_owned();
            let object = DomException::new(reason, "DataCloneError".into()).into_object();
            let object = publish(session, object)?;
            return Some(DataReply::exception(object));
        } else {
            policy(stage, facts)
        };
        action.lower(session, 0)
    })
}
