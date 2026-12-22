//! Message payload leases pin bytes and transfer records until V8 has copied
//! each value into the receiving Isolate.
use super::*;
#[repr(C)]
#[derive(Default)]
pub(crate) struct Delivery {
    pub ticket: u64,
    pub bytes: *const u8,
    pub byte_count: usize,
    pub origin: *const u16,
    pub origin_length: usize,
    pub flags: u32,
    pub event: DataObject,
    pub objects: *const DataObject,
    pub object_count: usize,
    pub ports: *const DataObject,
    pub port_count: usize,
}
impl Delivery {
    pub const FAILED: u32 = 1;
}
const _: () = assert!(size_of::<Delivery>() == 96 && std::mem::offset_of!(Delivery, event) == 48);
pub(super) struct Lease {
    _packet: Packet,
    _objects: Vec<DataObject>,
    _ports: Vec<DataObject>,
    origin: Vec<u16>,
    target: u64,
}
impl State {
    pub(super) fn take_endpoint(&self, target: u64, realm: u32) -> Option<Binding> {
        self.handles.get(&target).copied().or_else(|| {
            self.windows.get(&realm).map(|endpoint| Binding {
                realm,
                endpoint: *endpoint,
                kind: Kind::Global,
                started: true,
            })
        })
    }
}
pub(crate) fn take_message(s: &mut Session, target: u64, realm: u32) -> Option<Delivery> {
    let binding = s.messages.take_endpoint(target, realm)?;
    let mut packet = broker().receive(binding.endpoint)?;
    let failed = packet.finish == Some(true);
    let event_name = if failed { "error" } else { "message" };
    let brand = match s
        .plan
        .classes
        .get(if failed { "Event" } else { "MessageEvent" })
    {
        Some(brand) => *brand,
        None => {
            broker().discard(std::mem::take(&mut packet.ports));
            return None;
        }
    };
    let mut objects: Vec<DataObject> = Vec::with_capacity(packet.objects.len());
    for object in std::mem::take(&mut packet.objects) {
        let Some(object) = publish(s, object) else {
            for object in &objects {
                s.objects.remove(&object.handle);
            }
            broker().discard(std::mem::take(&mut packet.ports));
            return None;
        };
        objects.push(object);
    }
    let event_kind = event_name.encode_utf16().collect::<Vec<_>>();
    let event = if failed {
        events::event(&event_kind, false, false, false, false)
    } else {
        events::message_event(&event_kind)
    };
    let mut port_objects = Vec::with_capacity(packet.ports.len());
    for _ in &packet.ports {
        let Some(object) = publish(s, events::target_for("MessagePort")) else {
            for object in objects.iter().chain(&port_objects) {
                s.objects.remove(&object.handle);
            }
            broker().discard(std::mem::take(&mut packet.ports));
            return None;
        };
        port_objects.push(object);
    }
    for (endpoint, object) in std::mem::take(&mut packet.ports)
        .into_iter()
        .zip(&port_objects)
    {
        s.messages
            .bind(binding.realm, object.handle, endpoint, Kind::Port);
    }
    let event_handle = s.insert(event);
    let origin = packet.origin.encode_utf16().collect::<Vec<_>>();
    let source = match s.messages.handles.get(&target).map(|binding| binding.kind) {
        Some(Kind::Port) => 0,
        // DedicatedWorker is not a MessageEventSource. A message delivered
        // from its owner to a Window therefore has a null source in Chrome.
        Some(Kind::Worker) => 0,
        _ if s.messages.worker().is_some() => 0,
        _ => s
            .timelines
            .get(&realm)
            .and_then(|_| {
                s.timelines.iter().find_map(|(&id, t)| {
                    (id == packet.source)
                        .then_some(t.window)
                        .flatten()
                        .map(|(global, _)| global)
                })
            })
            .unwrap_or(0),
    };
    if !failed {
        s.messages.event_meta.insert(
            event_handle,
            EventMeta {
                origin: origin.clone(),
                source,
            },
        );
    }
    s.messages.leases.insert(
        event_handle,
        Lease {
            _packet: packet,
            _objects: objects,
            _ports: port_objects,
            origin,
            target,
        },
    );
    let lease = s.messages.leases.get(&event_handle)?;
    let delivery = Delivery {
        ticket: event_handle,
        bytes: lease._packet.bytes.as_ptr(),
        byte_count: lease._packet.bytes.len(),
        origin: lease.origin.as_ptr(),
        origin_length: lease.origin.len(),
        flags: if failed { Delivery::FAILED } else { 0 },
        event: DataObject {
            handle: event_handle,
            brand,
        },
        objects: lease._objects.as_ptr(),
        object_count: lease._objects.len(),
        ports: lease._ports.as_ptr(),
        port_count: lease._ports.len(),
    };
    Some(delivery)
}
#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_take_message(
    s: &mut Session,
    target: u64,
    realm: u32,
    out: *mut Delivery,
) -> bool {
    crate::reply(out, || take_message(s, target, realm))
}
#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_finish_message(s: *mut Session, event: u64) {
    if let Some(s) = unsafe { s.as_mut() } {
        if let Some(lease) = s.messages.leases.remove(&event)
            && s.messages.finished_workers.contains(&lease.target)
        {
            let realm = s.messages.handles.get(&lease.target).map_or(0, |b| b.realm);
            if !s.messages.runnable(realm) {
                s.messages.finished_workers.remove(&lease.target);
                s.messages.release_finished(lease.target);
            }
        }
        s.messages.event_meta.remove(&event);
    }
}
