//! Session state is owner-local. Only immutable plans can cross owners.
use crate::{Arg, Interface, Member, Plan, Slot, plan};
use anyhow::{Context, Result, ensure};
use pyv8c_web::{Action, Object, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    ffi::CStr,
    ptr,
    sync::{Arc, Mutex, OnceLock},
};

#[repr(C)]
struct View {
    version: u32,
    size: u32,
    window: u32,
    count: u32,
    interfaces: *const Interface,
    members: *const Member,
    slots: *const Slot,
    args: *const Arg,
    strings: *const u8,
}
#[repr(C)]
struct Field {
    name: *const u8,
    len: usize,
    value: f64,
}
#[repr(C)]
#[derive(Default)]
struct Reply {
    kind: u32,
    interface_id: u32,
    object: u64,
    number: f64,
    fields: *const Field,
    count: usize,
}
const _: () = assert!(
    size_of::<View>() == 56
        && size_of::<Interface>() == 40
        && size_of::<Member>() == 36
        && size_of::<Slot>() == 20
        && size_of::<Arg>() == 16
        && size_of::<Reply>() == 40
);

pub(super) fn load(bytes: &[u8]) -> Result<Arc<Plan>> {
    static CACHE: OnceLock<Mutex<HashMap<[u8; 32], Arc<Plan>>>> = OnceLock::new();
    ensure!(bytes.len() <= 64 * 1024 * 1024, "oversize IDL archive");
    let digest: [u8; 32] = Sha256::digest(bytes).into();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(plan) = CACHE
        .get()
        .and_then(|cache| cache.lock().ok()?.get(&digest).cloned())
    {
        return Ok(plan);
    }
    let pkg = pyv8c_idl::IdlPackage::from_bytes(bytes)?;
    let built = Arc::new(plan::link(&pkg)?);
    let cache = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(plan) = cache.get(&digest) {
        return Ok(plan.clone());
    }
    // Keep a small bounded set so independently-created hosts share their
    // checked plan without retaining arbitrary user archives forever.
    if cache.len() >= 16 {
        return Ok(built);
    }
    drop(cache);
    CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(digest)
        .or_insert_with(|| built.clone());
    Ok(built)
}

pub(crate) struct Session {
    pub(crate) plan: Arc<Plan>,
    pub(crate) objects: HashMap<u64, Object>,
    pub(crate) effects: crate::events::Effects,
    pub(crate) services: crate::service::Services,
    pub(crate) trace: crate::trace::State,
    fields: Vec<Field>,
    misses: HashMap<u32, u64>,
    report: Vec<u8>,
    next: u64,
}
impl Plan {
    pub(crate) fn name(&self, offset: u32) -> &str {
        CStr::from_bytes_until_nul(&self.strings[offset as usize..])
            .unwrap()
            .to_str()
            .unwrap()
    }
}
impl Session {
    pub(crate) fn name(&self, offset: u32) -> &str {
        self.plan.name(offset)
    }
    pub(crate) fn allocate_id(&mut self) -> u64 {
        self.next = self.next.checked_add(1).expect("exhausted object handles");
        self.next
    }
    pub(crate) fn insert(&mut self, obj: Object) -> u64 {
        let id = self.allocate_id();
        self.objects.insert(id, obj);
        id
    }
    fn accepts(&self, slot: u32, id: u64) -> bool {
        let Some(Some(cap)) = self.plan.functions.get(slot as usize) else {
            return false;
        };
        matches!(cap.action, Action::Construct | Action::Static)
            || self
                .objects
                .get(&id)
                .is_some_and(|o| o.supports(cap.interface))
    }
    fn invoke(&mut self, slot: u32, id: u64, values: &[f64]) -> Option<Reply> {
        if !self.accepts(slot, id) {
            return None;
        }
        let cap = self.plan.functions[slot as usize]?;
        if values.len() != cap.fields.len() {
            return None;
        }
        let mut reply = Reply::default();
        match (cap.invoke)(self.objects.get_mut(&id), values) {
            Value::Undefined => (),
            Value::Number(value) => {
                reply.kind = 1;
                reply.number = value;
            }
            Value::Object(obj) => {
                if obj.interface() != cap.interface {
                    return None;
                }
                reply.kind = 2;
                reply.interface_id = self.plan.slots[slot as usize].owner;
                reply.object = self.insert(obj);
            }
            Value::Record(fields) => {
                self.fields.clear();
                self.fields
                    .extend(fields.into_iter().map(|(name, value)| Field {
                        name: name.as_ptr(),
                        len: name.len(),
                        value,
                    }));
                reply.kind = 3;
                reply.fields = self.fields.as_ptr();
                reply.count = self.fields.len();
            }
        }
        Some(reply)
    }
}

// The engine owns the returned pointer. All borrowed spans become invalid on close.
#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_open(
    archive: *const u8,
    size: usize,
    out: *mut View,
    error: *mut u8,
    len: usize,
) -> *mut Session {
    let result = std::panic::catch_unwind(|| -> Result<_> {
        ensure!(
            !archive.is_null() && size <= 64 * 1024 * 1024 && !out.is_null(),
            "invalid plan input"
        );
        let p = load(unsafe { std::slice::from_raw_parts(archive, size) })
            .context("Window binding plan")?;
        let view = View {
            version: 2,
            size: size_of::<View>() as u32,
            window: p.window,
            count: p.interfaces.len().try_into()?,
            interfaces: p.interfaces.as_ptr(),
            members: p.members.as_ptr(),
            slots: p.slots.as_ptr(),
            args: p.args.as_ptr(),
            strings: p.strings.as_ptr(),
        };
        unsafe { out.write(view) };
        Ok(Box::into_raw(Box::new(Session {
            plan: p,
            objects: HashMap::new(),
            effects: Default::default(),
            services: Default::default(),
            trace: Default::default(),
            fields: Vec::new(),
            misses: HashMap::new(),
            report: Vec::new(),
            next: 0,
        })))
    });
    let reason = match result {
        Ok(Ok(p)) => return p,
        Ok(Err(e)) => format!("{e:#}"),
        Err(_) => "binding initialization panic".to_owned(),
    };
    if !error.is_null() && len > 0 {
        let n = reason.len().min(len - 1);
        unsafe {
            ptr::copy_nonoverlapping(reason.as_ptr(), error, n);
            error.add(n).write(0)
        }
    }
    ptr::null_mut()
}
#[unsafe(no_mangle)]
extern "C" fn bindings_miss(session: &mut Session, index: u32) {
    if (index as usize) < session.plan.slots.len() {
        let n = session.misses.entry(index).or_default();
        *n = n.saturating_add(1);
    }
}
#[unsafe(no_mangle)]
extern "C" fn bindings_report(session: &mut Session, reset: bool, len: &mut usize) -> *const u8 {
    let mut counts = std::collections::BTreeMap::<String, u64>::new();
    for (&id, &n) in &session.misses {
        let slot = &session.plan.slots[id as usize];
        let owner = session.name(session.plan.interfaces[slot.owner as usize].name);
        let action = match session.plan.actions[id as usize] {
            Action::Get => "getter",
            Action::Set => "setter",
            Action::Construct => "constructor",
            Action::Static | Action::Method => "method",
        };
        let key = if action == "constructor" {
            format!("{owner}.constructor")
        } else {
            format!("{owner}.{}.{action}", session.name(slot.member))
        };
        let count = counts.entry(key).or_default();
        *count = count.saturating_add(n);
    }
    let Ok(data) = serde_json::to_vec(&counts) else {
        return ptr::null();
    };
    if reset {
        session.misses.clear()
    }
    session.report = data;
    *len = session.report.len();
    session.report.as_ptr()
}
#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_accepts(s: *const Session, slot: u32, id: u64) -> bool {
    unsafe { s.as_ref() }.is_some_and(|s| s.accepts(slot, id))
}
#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_call(
    s: *mut Session,
    slot: u32,
    id: u64,
    args: *const f64,
    count: usize,
    reply: *mut Reply,
) -> bool {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if reply.is_null()
            || s.is_null()
            || count > u32::MAX as usize
            || (count != 0 && args.is_null())
        {
            return false;
        }
        let values = if count == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(args, count) }
        };
        let Some(result) = unsafe { &mut *s }.invoke(slot, id, values) else {
            return false;
        };
        unsafe { reply.write(result) };
        true
    }))
    .unwrap_or(false)
}
#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_release(s: *mut Session, id: u64) {
    if let Some(s) = unsafe { s.as_mut() } {
        s.objects.remove(&id);
        s.services.release(id);
        s.effects.release(id);
    }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_close(s: *mut Session) {
    if !s.is_null() {
        drop(unsafe { Box::from_raw(s) });
    }
}
