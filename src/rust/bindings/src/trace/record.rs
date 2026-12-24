use super::{
    Plan, identity, source,
    value::{Input, Snapshot, Value},
};
use serde::Serialize;
use std::{rc::Rc, slice};

enum Origin {
    Binding {
        slot: u32,
        target: u32,
        arguments: Vec<Snapshot>,
    },
    Property {
        brand: u32,
        kind: u32,
        key: Box<str>,
    },
}

impl Origin {
    fn arguments(&self) -> &[Snapshot] {
        match self {
            Self::Binding { arguments, .. } => arguments,
            Self::Property { .. } => &[],
        }
    }

    fn identify<'a>(&'a self, plan: &'a Plan) -> (&'a str, &'a str, &'static str, &'static str) {
        match self {
            Self::Binding { slot, target, .. } => identity(plan, *slot as usize, *target),
            Self::Property { brand, kind, key } => (
                plan.name(plan.interfaces[*brand as usize].name),
                key,
                super::filter::PROBES[*kind as usize],
                "property",
            ),
        }
    }
}

pub(super) struct Record {
    sequence: u64,
    call_id: u64,
    timestamp_ns: u128,
    realm_id: u32,
    generation: u32,
    depth: u32,
    origin: Origin,
    flags: u32,
    receiver: Snapshot,
    value: Snapshot,
    error: Option<Snapshot>,
    script: Option<Rc<str>>,
}

#[derive(Serialize)]
pub(super) struct Event<'a> {
    sequence: u64,
    call_id: u64,
    timestamp_ns: u128,
    page_id: u64,
    realm_id: u32,
    generation: u32,
    depth: u32,
    kind: &'static str,
    interface: &'a str,
    member: &'a str,
    route: &'static str,
    receiver: Value<'a>,
    arguments: Vec<Value<'a>>,
    value: Value<'a>,
    error: Option<Value<'a>>,
    outcome: &'static str,
    is_construct: bool,
    truncated: bool,
    phase: &'static str,
    script: Option<&'a str>,
}

impl Record {
    pub(super) fn capture(
        plan: &Plan,
        input: &Input,
        sequence: u64,
        timestamp_ns: u128,
        last: &mut Option<Rc<str>>,
    ) -> Self {
        // Property probes have no callable slot and never borrow argument data.
        let mut origin = if let Some(p) = unsafe { input.property.as_ref() } {
            let key = String::from_utf16_lossy(unsafe { slice::from_raw_parts(p.key, p.length) });
            Origin::Property {
                brand: p.brand,
                kind: p.kind,
                key: key.into_boxed_str(),
            }
        } else {
            Origin::Binding {
                slot: input.slot,
                target: input.target,
                arguments: Vec::new(),
            }
        };
        let member = match &origin {
            Origin::Binding { slot, .. } => plan.name(plan.slots[*slot as usize].member),
            Origin::Property { key, .. } => key,
        };
        let hide = matches!(
            member,
            "cookie" | "password" | "authorization" | "setRequestHeader"
        );
        let preview = |v: &super::value::RawValue| {
            if hide {
                Snapshot::Tagged("redacted", None)
            } else {
                v.snapshot()
            }
        };
        let script = unsafe { source(input.script, input.script_length) }.map(|url| {
            if let Some(previous) = last
                && previous.as_ref() == url
            {
                return previous.clone();
            }
            let url: Rc<str> = url.into();
            *last = Some(url.clone());
            url
        });
        use pyv8c_web::Action;
        let value = if let Origin::Binding {
            slot, arguments, ..
        } = &mut origin
        {
            let args = unsafe { slice::from_raw_parts(input.args, input.count) };
            match plan.calls[*slot as usize].action {
                Action::Set => args
                    .first()
                    .map(preview)
                    .unwrap_or(Snapshot::Tagged("undefined", None)),
                Action::Get => preview(&input.value),
                _ => {
                    *arguments = args.iter().map(preview).collect();
                    preview(&input.value)
                }
            }
        } else {
            preview(&input.value)
        };
        Self {
            sequence,
            call_id: input.call_id,
            timestamp_ns,
            realm_id: input.realm,
            generation: input.generation,
            depth: input.depth,
            origin,
            flags: input.flags,
            receiver: input.receiver.snapshot(),
            value,
            error: (input.flags & 2 != 0).then(|| preview(&input.error)),
            script,
        }
    }

    pub(super) fn event<'a>(&'a self, page_id: u64, plan: &'a Plan) -> Event<'a> {
        let (interface, member, kind, route) = self.origin.identify(plan);
        Event {
            sequence: self.sequence,
            call_id: self.call_id,
            timestamp_ns: self.timestamp_ns,
            page_id,
            realm_id: self.realm_id,
            generation: self.generation,
            depth: self.depth,
            kind,
            interface,
            member,
            route,
            receiver: self.receiver.view(plan),
            arguments: self
                .origin
                .arguments()
                .iter()
                .map(|arg| arg.view(plan))
                .collect(),
            value: self.value.view(plan),
            error: self.error.as_ref().map(|e| e.view(plan)),
            outcome: if matches!(self.origin, Origin::Property { .. }) {
                "probe"
            } else if self.flags & 8 != 0 {
                "call"
            } else if self.error.is_some() {
                "throw"
            } else {
                "return"
            },
            is_construct: self.flags & 1 != 0,
            truncated: self.flags & 4 != 0,
            phase: if self.flags & 8 != 0 {
                "enter"
            } else {
                "complete"
            },
            script: self.script.as_deref(),
        }
    }
}
