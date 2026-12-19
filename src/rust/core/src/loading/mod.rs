//! Engine-independent document loading. One turn yields owned host actions; no
//! borrow of the tree or scheduler survives a call into user code.
mod discovery;
mod dynamic;
use crate::{
    dom::{Dom, document::Ready},
    error::ErrorCode,
};
pub(crate) use discovery::Fetch;
pub(crate) use dynamic::{Preparation, ScriptContext};
use std::collections::{HashMap, HashSet};

#[derive(PartialEq, Eq, Clone, Copy)]
enum Kind {
    Blocking,
    Deferred,
    Async,
    Style,
    Image,
    Frame,
}
enum Payload {
    Local,
    Pending,
    Failed,
    Received { url: Vec<u8>, source: Vec<u8> },
    Consumed,
}
struct Resource {
    node: u64,
    kind: Kind,
    payload: Payload,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Action {
    ExecuteClassic {
        node: u64,
        source: Vec<u8>,
        url: Vec<u8>,
    },
    Load(u64),
    Error(u64),
    AttachFrame(u64),
    ReadyChange,
    DocumentParsed,
    WindowLoad,
}
#[derive(Debug, PartialEq)]
pub(crate) enum Step {
    Wait,
    Run(Vec<Action>),
    Finish(Vec<Action>),
}

#[derive(Default)]
pub(crate) struct Documents {
    pub loads: HashMap<u64, Load>,
    pub frames: HashSet<(u64, u64)>,
}
impl Documents {
    // A script inserted by a final readystatechange/load listener outlives
    // the navigation waiter. Keep its transport, never dispatch load twice.
    pub fn end(
        &mut self,
        dom: &mut Dom,
        realm: u64,
        cancel: bool,
        now: u64,
    ) -> Result<(bool, bool), ErrorCode> {
        let Some(mut load) = self.loads.remove(&realm) else {
            return Ok((true, false));
        };
        let notify = !load.background;
        if !cancel && notify && load.dynamic.pending() {
            load.background = true;
            load.resources.clear();
            load.deadline = now.saturating_add(30_000_000_000);
            load.turn = Turn::Runnable;
            self.loads.insert(realm, load);
            return Ok((true, true));
        }
        load.dynamic.cancel(dom)?;
        if notify {
            dom.advance_parser(load.document, 0, true)
                .map_err(|_| ErrorCode::StaleDocument)?;
        }
        Ok((notify, false))
    }
    pub fn frame(&mut self, realm: u64, node: u64, start: bool) {
        if start {
            self.frames.insert((realm, node));
        } else if self.frames.remove(&(realm, node))
            && let Some(load) = self.loads.get_mut(&realm)
        {
            load.wake();
        }
    }
    pub fn step(&mut self, dom: &mut Dom, realm: u64) -> Result<Step, ErrorCode> {
        let load = self.loads.get_mut(&realm).ok_or(ErrorCode::StaleDocument)?;
        let blocked = self.frames.iter().any(|&(parent, _)| parent == realm);
        let step = load.advance(dom, blocked)?;
        load.turn = if matches!(step, Step::Run(_)) {
            Turn::Runnable
        } else {
            Turn::Waiting
        };
        Ok(step)
    }
}
#[derive(PartialEq)]
enum Turn {
    Waiting,
    Runnable,
    Queued,
}
pub(crate) struct Load {
    pub deadline: u64,
    pub document: u64,
    url: String,
    resources: Vec<Resource>,
    visible: usize,
    parsed: bool,
    turn: Turn,
    dynamic: dynamic::Dynamic,
    background: bool,
}
impl Load {
    pub fn begin(
        dom: &mut Dom,
        document: u64,
        url: String,
        base: &mut String,
        html: &str,
        scripts: bool,
        deadline: u64,
    ) -> Result<(Self, Vec<Fetch>), ErrorCode> {
        let nodes = dom
            .parse_document(document, html)
            .map_err(|_| ErrorCode::StaleDocument)?;
        let (resources, requests) = discovery::discover(dom, nodes, base, scripts)?;
        dom.set_document_url(document, url.clone());
        dom.set_ready_state(document, Ready::Loading)?;
        Ok((
            Self {
                deadline,
                document,
                url,
                resources,
                visible: 0,
                parsed: false,
                turn: Turn::Runnable,
                dynamic: dynamic::Dynamic::default(),
                background: false,
            },
            requests,
        ))
    }
    pub fn needs_turn(&self, now: u64) -> bool {
        self.turn == Turn::Runnable || now >= self.deadline
    }
    pub fn take_turn(&mut self, now: u64) -> Result<u64, ErrorCode> {
        if now >= self.deadline {
            return Err(ErrorCode::TimedOut);
        }
        if self.turn != Turn::Runnable {
            return Ok(0);
        }
        self.turn = Turn::Queued;
        Ok(self.deadline)
    }
    fn wake(&mut self) {
        if self.turn == Turn::Waiting {
            self.turn = Turn::Runnable;
        }
    }
    pub fn receive(
        &mut self,
        node: u64,
        status: u32,
        url: &[u8],
        body: &[u8],
    ) -> Result<(), ErrorCode> {
        if self.dynamic.receive(node, status, url, body) {
            self.wake();
            return Ok(());
        }
        let item = self
            .resources
            .iter_mut()
            .find(|r| r.node == node && matches!(r.payload, Payload::Pending))
            .ok_or(ErrorCode::StaleDocument)?;
        item.payload = if !(200..300).contains(&status) {
            Payload::Failed
        } else if matches!(item.kind, Kind::Image | Kind::Style) {
            Payload::Local
        } else {
            Payload::Received {
                url: url.to_vec(),
                source: body.to_vec(),
            }
        };
        self.wake();
        Ok(())
    }
    fn advance(&mut self, dom: &mut Dom, blocked: bool) -> Result<Step, ErrorCode> {
        use Action::*;
        let doc = self.document;
        if let Some(step) = self.dynamic.next(dom, doc)? {
            return Ok(step);
        }
        if self.background {
            return Ok(if self.dynamic.pending() {
                Step::Wait
            } else {
                Step::Finish(vec![])
            });
        }
        let mut style_pending = false;
        for item in &mut self.resources[..self.visible] {
            if matches!(item.payload, Payload::Consumed) {
                continue;
            }
            if item.kind == Kind::Style {
                style_pending = true;
            }
            if matches!(item.kind, Kind::Image | Kind::Style | Kind::Async)
                && !matches!(item.payload, Payload::Pending)
            {
                return item.run(dom, doc, &self.url);
            }
        }
        if dom.ready_state(doc).map_err(|_| ErrorCode::StaleDocument)? == Ready::Loading {
            // A blocked parser script is already visible. Never attach it twice.
            if self.visible > 0 {
                let item = &mut self.resources[self.visible - 1];
                if item.kind == Kind::Blocking && !matches!(item.payload, Payload::Consumed) {
                    if style_pending {
                        return Ok(Step::Wait);
                    }
                    return item.run(dom, doc, &self.url);
                }
            }
            while let Some(item) = self.resources.get_mut(self.visible) {
                dom.advance_parser(doc, item.node, false)
                    .map_err(|_| ErrorCode::StaleDocument)?;
                self.visible += 1;
                match item.kind {
                    Kind::Blocking if style_pending => return Ok(Step::Wait),
                    Kind::Blocking | Kind::Frame => return item.run(dom, doc, &self.url),
                    Kind::Deferred => continue,
                    Kind::Style => style_pending = true,
                    _ => {}
                }
                if !matches!(item.payload, Payload::Pending) {
                    return item.run(dom, doc, &self.url);
                }
            }
            dom.advance_parser(doc, 0, false)
                .map_err(|_| ErrorCode::StaleDocument)?;
            dom.set_ready_state(doc, Ready::Interactive)?;
            return Ok(Step::Run(vec![ReadyChange]));
        }
        if !self.parsed {
            for item in &mut self.resources {
                if item.kind == Kind::Deferred && !matches!(item.payload, Payload::Consumed) {
                    if style_pending {
                        return Ok(Step::Wait);
                    }
                    return item.run(dom, doc, &self.url);
                }
            }
            self.parsed = true;
            return Ok(Step::Run(vec![DocumentParsed]));
        }
        if blocked
            || self.dynamic.pending()
            || self
                .resources
                .iter()
                .any(|r| !matches!(r.payload, Payload::Consumed))
        {
            return Ok(Step::Wait);
        }
        dom.set_ready_state(doc, Ready::Complete)?;
        Ok(Step::Finish(vec![ReadyChange, WindowLoad]))
    }
}
impl Resource {
    fn run(&mut self, dom: &Dom, doc: u64, page_url: &str) -> Result<Step, ErrorCode> {
        use Action::*;
        if matches!(self.payload, Payload::Pending) {
            return Ok(Step::Wait);
        }
        let payload = std::mem::replace(&mut self.payload, Payload::Consumed);
        let node = self.node;
        if !dom.connected(node)
            || dom
                .node(node)
                .map_err(|_| ErrorCode::UnknownObject)?
                .document
                != doc
        {
            return Ok(Step::Run(vec![]));
        }
        let actions = match (self.kind, payload) {
            (_, Payload::Failed) => vec![Error(node)],
            (Kind::Frame, _) => vec![AttachFrame(node)],
            (Kind::Image | Kind::Style, _) => vec![Load(node)],
            (_, Payload::Local) => {
                let text = dom
                    .text_content(node)
                    .map_err(|_| ErrorCode::UnknownObject)?;
                vec![ExecuteClassic {
                    node,
                    source: String::from_utf16_lossy(&text).into_bytes(),
                    url: page_url.as_bytes().to_vec(),
                }]
            }
            (_, Payload::Received { url, source }) => {
                vec![ExecuteClassic { node, source, url }, Load(node)]
            }
            _ => return Err(ErrorCode::InvalidArgument),
        };
        Ok(Step::Run(actions))
    }
}

#[cfg(test)]
mod tests;
