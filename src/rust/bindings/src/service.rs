//! Environment snapshots and mounted trees belong to the session, never the plan.
use super::{call::Session, environment};
use pyv8c_web::{
    Action,
    document::Snapshot,
    environment::Environment,
    events,
    tree::{self, ResultValue as Value, Tree},
};
use std::{
    cell::RefCell,
    collections::HashMap,
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
};

pub fn supports(owner: &str, key: &str, action: Action) -> bool {
    (action == Action::Get
        && (environment::supports(owner, key)
            || owner == "Window" && matches!(key, "document" | "navigator" | "screen")))
        || matches!(action, Action::Get | Action::Set | Action::Method)
            && tree::supports(owner, key, action == Action::Set)
}
pub fn mode(key: &str, action: Action) -> u32 {
    match key {
        "navigator" => 1,
        "screen" => 2,
        _ => u32::from(action == Action::Set),
    }
}
pub fn inputs(key: &str, action: Action) -> u32 {
    match key {
        "getElementById" | "getAttribute" | "hasAttribute" => 1,
        "setAttribute" => 2,
        _ => u32::from(action == Action::Set),
    }
}
struct Mounted {
    tree: Tree,
    pins: HashMap<u32, u64>,
}
#[derive(Default)]
pub(crate) struct Services {
    env: Environment,
    nodes: HashMap<u64, (Rc<RefCell<Mounted>>, u32)>,
    output: Vec<u16>,
}
impl Services {
    pub fn release(&mut self, id: u64) {
        if let Some((doc, node)) = self.nodes.remove(&id) {
            doc.borrow_mut().pins.remove(&node);
        }
    }
}
#[repr(C)]
#[derive(Default)]
struct Output {
    kind: u32,
    brand: u32,
    handle: u64,
    number: f64,
    ptr: *const u16,
    len: usize,
}
#[repr(C)]
struct Input {
    ptr: *const u16,
    len: usize,
}
const _: () = assert!(size_of::<Output>() == 40 && size_of::<Input>() == 16);
impl Input {
    unsafe fn read(&self) -> String {
        if self.len == 0 {
            String::new()
        } else {
            String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(self.ptr, self.len) })
        }
    }
}
impl Session {
    fn class_id(&self, name: &str) -> Option<u32> {
        self.plan.classes.get(name).copied()
    }
    fn expose(&mut self, doc: Rc<RefCell<Mounted>>, node: u32) -> Option<Output> {
        let brand = doc.borrow().tree.brand(node);
        let index = self.class_id(brand)?;
        let existing = doc.borrow().pins.get(&node).copied();
        let handle = existing.unwrap_or_else(|| {
            let handle = self.insert(events::target_for(brand));
            doc.borrow_mut().pins.insert(node, handle);
            self.services.nodes.insert(handle, (doc, node));
            handle
        });
        Some(Output {
            kind: 5,
            handle,
            brand: index,
            ..Default::default()
        })
    }
    fn output(&mut self, value: Value, doc: Option<Rc<RefCell<Mounted>>>) -> Option<Output> {
        let mut out = Output::default();
        match value {
            Value::Null => out.kind = 1,
            Value::Bool(v) => {
                out.kind = 2;
                out.number = f64::from(v);
            }
            Value::Number(v) => {
                out.kind = 3;
                out.number = v;
            }
            Value::Text(s) => {
                self.services.output.clear();
                self.services.output.extend(s.encode_utf16());
                out.kind = 4;
                out.ptr = self.services.output.as_ptr();
                out.len = self.services.output.len();
            }
            Value::Node(id) => return self.expose(doc?, id),
            Value::Undefined => (),
        }
        Some(out)
    }
    fn serve(&mut self, slot: u32, receiver: u64, global: bool, args: &[String]) -> Option<Output> {
        let row = self.plan.slots.get(slot as usize)?;
        if row.kind != super::plan::SERVICE || row.count as usize != args.len() {
            return None;
        }
        let key = self.name(row.member);
        let interface = self.name(self.plan.interfaces[row.owner as usize].name);
        if row.owner == self.plan.window {
            if !global {
                return None;
            }
            let intrinsic = match key {
                "document" => Some(""),
                "navigator" => Some("Navigator"),
                "screen" => Some("Screen"),
                _ => None,
            };
            if let Some(brand) = intrinsic {
                let index = row.first;
                let mut out = Output {
                    kind: 6,
                    number: index as f64,
                    ..Default::default()
                };
                if index != 0 && receiver == 0 {
                    out.brand = self.class_id(brand)?;
                    out.handle = self.insert(pyv8c_web::environment::object(brand)?);
                }
                return Some(out);
            }
        } else if !super::overrides::bindings_override_receiver(self, slot, receiver, false) {
            return None;
        }
        if let Some(value) = environment::value(&self.services.env, interface, key) {
            let result = match value {
                serde_json::Value::String(s) => Value::Text(s),
                serde_json::Value::Bool(b) => Value::Bool(b),
                serde_json::Value::Number(n) => Value::Number(n.as_f64()?),
                serde_json::Value::Array(a) => {
                    self.services.output = serde_json::to_string(&a).ok()?.encode_utf16().collect();
                    return Some(Output {
                        kind: 7,
                        ptr: self.services.output.as_ptr(),
                        len: self.services.output.len(),
                        ..Default::default()
                    });
                }
                _ => return None,
            };
            return self.output(result, None);
        }
        let (doc, id) = self.services.nodes.get(&receiver)?.clone();
        let value = doc
            .borrow_mut()
            .tree
            .invoke(id, key, row.first != 0, args)?;
        self.output(value, Some(doc))
    }
}
fn guarded(op: impl FnOnce() -> Option<()>) -> bool {
    catch_unwind(AssertUnwindSafe(op)).is_ok_and(|r| r.is_some())
}
#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_mount(
    s: &mut Session,
    bytes: *const u8,
    len: usize,
    out: &mut Output,
) -> bool {
    guarded(|| {
        let doc: Snapshot =
            serde_json::from_slice(unsafe { std::slice::from_raw_parts(bytes, len) }).ok()?;
        if !doc.is_valid() {
            return None;
        }
        *out = s.expose(
            Rc::new(RefCell::new(Mounted {
                tree: Tree {
                    snapshot: doc,
                    ready: 0,
                },
                pins: HashMap::new(),
            })),
            0,
        )?;
        Some(())
    })
}
#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_environment(s: &mut Session, bytes: *const u8, len: usize) -> bool {
    guarded(|| {
        s.services.env =
            serde_json::from_slice(unsafe { std::slice::from_raw_parts(bytes, len) }).ok()?;
        Some(())
    })
}
#[unsafe(no_mangle)]
extern "C" fn bindings_ready(s: &mut Session, id: u64, ready: usize) -> bool {
    guarded(|| {
        let (doc, 0) = s.services.nodes.get(&id)? else {
            return None;
        };
        let mut doc = doc.borrow_mut();
        if ready > 2 || ready < doc.tree.ready {
            return None;
        }
        doc.tree.ready = ready;
        Some(())
    })
}
#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_service(
    s: &mut Session,
    slot: u32,
    receiver: u64,
    global: bool,
    args: *const Input,
    len: usize,
    out: &mut Output,
) -> bool {
    guarded(|| {
        if len > 2 {
            return None;
        }
        let inputs = if len == 0 {
            &[][..]
        } else if args.is_null() {
            return None;
        } else {
            unsafe { std::slice::from_raw_parts(args, len) }
        };
        let args = inputs
            .iter()
            .map(|v| unsafe { v.read() })
            .collect::<Vec<_>>();
        *out = s.serve(slot, receiver, global, &args)?;
        Some(())
    })
}
