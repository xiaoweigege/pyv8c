//! Ordinary HTML nodes owned entirely by Rust. IDs never repeat in a Runtime.
use std::collections::{HashMap, HashSet, VecDeque};

use crate::error::ErrorCode;
mod attributes;
pub(crate) mod command;
pub(crate) mod document;
mod gc;
mod mutation;
mod objects;
pub(crate) use objects::NativeObject;
mod parser;
mod query;
mod script;
mod tokens;
mod tree;
mod web_api;
use document::Ready;
// Domain exception, distinct from runtime status codes.
pub const INDEX_SIZE: i32 = 0x100;
pub const INVALID_CHARACTER: i32 = ErrorCode::InvalidCharacter as i32;
pub const HIERARCHY: i32 = ErrorCode::HierarchyRequest as i32;
pub const NOT_FOUND: i32 = ErrorCode::NotFound as i32;
pub const SYNTAX: i32 = ErrorCode::Syntax as i32;
pub const UNSUPPORTED: i32 = ErrorCode::NotSupported as i32;
type Result<T> = std::result::Result<T, i32>;

pub struct Node {
    pub kind: u64,
    pub realm: u64,
    pub document: u64,
    pub parent: u64,
    index: usize,
    pub children: Vec<u64>,
    pub name: String,
    pub attrs: indexmap::IndexMap<String, Vec<u16>>,
    text: Vec<u16>,
    ready: Ready,
    script_started: bool,
    force_async: bool,
    pins: usize,
}

use crate::Receiver as Interface;
impl Node {
    pub(crate) fn interface(&self) -> Interface {
        match (self.kind, self.name.as_str()) {
            (9, _) => Interface::Document,
            (3, _) => Interface::Text,
            (8, _) => Interface::Comment,
            (1, "script") => Interface::Script,
            (1, "iframe") => Interface::Frame,
            (1, "div") => Interface::Div,
            _ => Interface::Html,
        }
    }
}

#[derive(Clone)]
pub struct Mutation {
    pub kind: u64,
    pub nodes: [u64; 5], // target, added, removed, previous, next
    pub name: Vec<u16>,
}

pub(crate) struct Observation {
    pub flags: u64,
    pub filter: Option<Vec<Vec<u16>>>,
}
#[derive(Default)]
pub struct Observer {
    owner_realm: u64,
    agent: u64,
    callback_realm: u64,
    targets: HashMap<u64, Observation>,
    pub pending: VecDeque<Mutation>,
}

#[derive(Default)]
pub struct Dom {
    next: u64,
    objects: objects::Objects,
    nodes: HashMap<u64, Node>,
    pub observers: std::collections::BTreeMap<u64, Observer>,
    queued_agents: HashSet<u64>,
    pub events: crate::events::Events,
    active: HashMap<u64, u64>,
    current_scripts: Vec<(u64, u64)>,
    urls: HashMap<u64, String>,
    parsers: HashMap<u64, VecDeque<(u64, u64)>>,
    created: u64,
    reclaimed: u64,
}

impl Dom {
    pub fn node(&self, id: u64) -> Result<&Node> {
        self.nodes.get(&id).ok_or(5)
    }

    fn allocate(&mut self, kind: u64, realm: u64, document: u64, name: &str) -> u64 {
        self.next = self.next.checked_add(1).expect("node ID exhausted");
        self.nodes.insert(
            self.next,
            Node {
                kind,
                realm,
                document,
                parent: 0,
                index: 0,
                children: Vec::new(),
                name: name.into(),
                attrs: Default::default(),
                text: Vec::new(),
                ready: Ready::Complete,
                script_started: false,
                force_async: name == "script",
                pins: 0,
            },
        );
        self.created += 1;
        self.next
    }

    pub fn element(&mut self, doc: u64, name: &[u16]) -> Result<u64> {
        let owner = self.node(doc)?;
        if owner.kind != 9 {
            return Err(HIERARCHY);
        }
        let realm = owner.realm;
        let name = checked_name(name)?.to_ascii_lowercase();
        Ok(self.allocate(1, realm, doc, &name))
    }
}

fn checked_name(value: &[u16]) -> Result<String> {
    let value = String::from_utf16(value).map_err(|_| INVALID_CHARACTER)?;
    let start = |c: char| c.is_alphabetic() || c == '_' || c == ':';
    let mut chars = value.chars();
    if !chars.next().is_some_and(start)
        || !chars.all(|c| start(c) || c.is_numeric() || "-.".contains(c))
    {
        return Err(INVALID_CHARACTER);
    }
    Ok(value)
}

#[cfg(test)]
mod tests;
