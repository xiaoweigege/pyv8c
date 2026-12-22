//! Links an untrusted Window surface with executable Rust capabilities.
mod call;
mod collections;
mod data;
mod environment;
mod events;
mod messaging;
mod overrides;
mod plan;
mod service;
mod storage;
mod timing;
mod trace;

#[repr(C)]
#[derive(Default)]
struct Interface {
    name: u32,
    parent: u32,
    first: u32,
    count: u32,
    slot: u32,
    flags: u32,
    length: u32,
    prototype_flags: u32,
    shape: u32,
    deferred: u32,
    error_prototype: u32,
    named_non_masking: u32,
    indexed: plan::PropertyPolicy,
    named: plan::PropertyPolicy,
}
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Member {
    name: u32,
    site: u32,
    kind: u32,
    flags: u32,
    length: u32,
    slot: u32,
    setter: u32,
    value: u32,
    unscopable: u32,
}
#[repr(C)]
#[derive(Default)]
struct Slot {
    owner: u32,
    member: u32,
    kind: u32,
    first: u32,
    count: u32,
    required: u32,
    cache: u32,
    returns_promise: u16,
    input: plan::EffectInput,
}
#[repr(C)]
#[derive(Default)]
struct Arg {
    name: u32,
    index: u32,
    default_value: f64,
}

// Rust-only dispatch metadata, parallel to slots. Never expose a web domain
// as an opcode or a new callback in the V8 ABI.
#[derive(Copy, Clone)]
enum Domain {
    Data(data::Domain),
    Environment,
    Style,
}

#[derive(Default)]
struct Plan {
    version: String,
    dom_rules: pyv8c_web::tree::DomRules,
    actions: Vec<pyv8c_web::Action>,
    classes: std::collections::HashMap<String, u32>,
    static_slots: std::collections::HashSet<u32>,
    interfaces: Vec<Interface>,
    members: Vec<Member>,
    inherited_instance_members: std::collections::HashSet<usize>,
    strings: Vec<u8>,
    slots: Vec<Slot>,
    args: Vec<Arg>,
    parameters: Vec<plan::Parameter>,
    functions: Vec<Option<pyv8c_web::Capability>>,
    domains: Vec<Option<Domain>>,
    global: u32,
}
pub use plan::coverage::coverage;

pub(crate) fn reply<T>(out: *mut T, action: impl FnOnce() -> Option<T>) -> bool {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    if out.is_null() {
        return false;
    }
    match catch_unwind(AssertUnwindSafe(action)) {
        Ok(Some(value)) => {
            unsafe { out.write(value) };
            true
        }
        _ => false,
    }
}
