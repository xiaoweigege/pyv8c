//! Classic scripts prepared by connected DOM mutations. Preparation is one-shot;
//! removing an already requested element does not undo the request.
use super::{Action, Fetch, Load, Payload, Step, Turn, discovery};
use crate::{dom::Dom, error::ErrorCode};
use std::collections::{HashMap, VecDeque};

pub(crate) struct ScriptContext<'a> {
    pub url: &'a str,
    pub base: &'a str,
    pub scripts: bool,
}

pub(crate) enum Preparation {
    Inline(Action),
    External(Option<Fetch>, u64),
}

#[derive(Default)]
pub(super) struct Dynamic {
    pending: HashMap<u64, Payload>,
    ordered: VecDeque<u64>,
    ready: VecDeque<u64>,
    running: Option<u64>,
}
impl Dynamic {
    fn insert(&mut self, node: u64, ordered: bool) {
        self.pending.insert(node, Payload::Pending);
        if ordered {
            self.ordered.push_back(node);
        }
    }
    pub(super) fn receive(&mut self, node: u64, status: u32, url: &[u8], body: &[u8]) -> bool {
        let Some(payload @ Payload::Pending) = self.pending.get_mut(&node) else {
            return false;
        };
        *payload = if (200..300).contains(&status) {
            Payload::Received {
                url: url.to_vec(),
                source: body.to_vec(),
            }
        } else {
            Payload::Failed
        };
        if !self.ordered.contains(&node) {
            self.ready.push_back(node);
        }
        while let Some(&first) = self.ordered.front() {
            if matches!(self.pending[&first], Payload::Pending) {
                break;
            }
            self.ordered.pop_front();
            self.ready.push_back(first);
        }
        true
    }
    pub(super) fn next(&mut self, dom: &mut Dom, document: u64) -> Result<Option<Step>, ErrorCode> {
        if let Some(id) = self.running.take() {
            dom.release(id).map_err(|_| ErrorCode::UnknownObject)?;
        }
        let Some(node) = self.ready.pop_front() else {
            return Ok(None);
        };
        self.running = Some(node);
        let item = self.pending.remove(&node).ok_or(ErrorCode::UnknownObject)?;
        let actions = if dom
            .node(node)
            .map_err(|_| ErrorCode::UnknownObject)?
            .document
            != document
        {
            vec![]
        } else {
            match item {
                Payload::Received { url, source } => vec![
                    Action::ExecuteClassic { node, source, url },
                    Action::Load(node),
                ],
                Payload::Failed => vec![Action::Error(node)],
                _ => return Err(ErrorCode::InvalidArgument),
            }
        };
        Ok(Some(Step::Run(actions)))
    }
    pub(super) fn pending(&self) -> bool {
        !self.pending.is_empty()
    }
    pub(super) fn cancel(self, dom: &mut Dom) -> Result<(), ErrorCode> {
        for id in self.pending.into_keys().chain(self.running) {
            dom.release(id).map_err(|_| ErrorCode::UnknownObject)?;
        }
        Ok(())
    }
}

impl super::Documents {
    pub fn prepare(
        &mut self,
        dom: &mut Dom,
        realm: u64,
        node: u64,
        doc: &ScriptContext<'_>,
        now: u64,
    ) -> Result<Option<Preparation>, ErrorCode> {
        let Ok(element) = dom.node(node) else {
            return Ok(None);
        };
        let document = element.document;
        if element.name != "script"
            || element.script_started()
            || !doc.scripts
            || !discovery::classic(element)
            || dom.active_document(realm) != Some(document)
            || !dom.connected(node)
        {
            return Ok(None);
        }
        let ordered = !dom
            .script_async(node)
            .map_err(|_| ErrorCode::UnknownObject)?;
        let Some(raw) = element.attrs.get("src") else {
            let text = dom
                .text_content(node)
                .map_err(|_| ErrorCode::UnknownObject)?;
            if text.is_empty() {
                return Ok(None);
            }
            dom.mark_script_started(node)
                .map_err(|_| ErrorCode::UnknownObject)?;
            return Ok(Some(Preparation::Inline(Action::ExecuteClassic {
                node,
                source: String::from_utf16_lossy(&text).into_bytes(),
                url: doc.url.as_bytes().to_vec(),
            })));
        };
        let fetch = discovery::resolve(raw, doc.base).map(|url| Fetch {
            node,
            url,
            base: doc.base.to_owned(),
        });
        let deadline = now.saturating_add(30_000_000_000);
        let load = self.loads.entry(realm).or_insert_with(|| Load {
            document,
            deadline,
            url: doc.url.to_owned(),
            resources: vec![],
            visible: 0,
            parsed: true,
            turn: Turn::Waiting,
            dynamic: Dynamic::default(),
            background: true,
        });
        if load.document != document {
            return Err(ErrorCode::StaleDocument);
        }
        dom.retain(node).map_err(|_| ErrorCode::UnknownObject)?;
        dom.mark_script_started(node)
            .map_err(|_| ErrorCode::UnknownObject)?;
        load.dynamic.insert(node, ordered);
        if fetch.is_none() {
            load.receive(node, 0, &[], &[])?;
        }
        Ok(Some(Preparation::External(fetch, load.deadline)))
    }
}
