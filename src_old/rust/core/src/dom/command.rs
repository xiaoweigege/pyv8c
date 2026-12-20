//! Owned command results. Raw pointers and allocation transfer stay in abi/dom.
use super::Dom;
use crate::error::ErrorCode;
command_tags!(DomOperation:u32 {
    CreateDocument = 1,
    CreateElement = 2,
    RetainObject = 3,
    ReleaseObject = 4,
    ReadAttribute = 7,
    SetAttribute = 8,
    RemoveAttribute = 9,
    AppendChild = 10,
    RemoveChild = 11,
    AdoptNode = 12,
    QuerySelector = 13,
    ReadDomStats = 14,
    DisconnectObserver = 16,
    TakeObserverRecords = 17,
    CollectGarbage = 18,
    DocumentUrl = 25,
    ScriptAsync = 27,
    SetScriptAsync = 28,
    ScriptSrc = 29,
    DetachNode = 31,
    DeliverObservers = 34,
});

pub(crate) struct Command<'a> {
    pub op: DomOperation,
    pub target: u64,
    pub related: u64,
    pub number: u64,
    pub first: &'a [u16],
    pub second: &'a [u16],
}
#[derive(Default)]
pub(crate) struct Output {
    pub node: u64,
    pub number: u64,
    pub text: Vec<u16>,
    pub ids: Vec<u64>,
    pub effects: Effects,
}
#[derive(Default)]
pub(crate) struct Effects {
    pub frames: Option<(u64, Vec<u64>)>,
    pub scripts: Vec<u64>,
    pub attribute_frame: Option<(u64, String)>,
}
impl Dom {
    pub fn run_dom(&mut self, req: Command<'_>) -> Result<Output, i32> {
        let mut reply = Output::default();
        let (first, second) = (req.first, req.second);
        let d = self;
        match req.op {
            DomOperation::CreateDocument => reply.node = d.document(req.related, req.number != 0),
            DomOperation::CreateElement => reply.node = d.element(req.target, first)?,
            DomOperation::RetainObject => {
                let (realm, brand) = d.retain_object(req.target)?;
                reply.node = realm;
                reply.number = brand as u64;
            }
            DomOperation::ReleaseObject => d.release_object(req.target)?,
            DomOperation::ReadAttribute => {
                let value = d.attr(req.target, first)?;
                reply.number = u64::from(value.is_some());
                reply.text = value.unwrap_or_default();
            }
            DomOperation::SetAttribute => {
                if d.set_attr(req.target, first, Some(second))? {
                    reply.effects.scripts = d.script_candidates(req.target, false);
                }
            }
            DomOperation::ScriptAsync => reply.number = u64::from(d.script_async(req.target)?),
            DomOperation::SetScriptAsync => d.set_script_async(req.target, req.number != 0)?,
            DomOperation::ScriptSrc => return Err(ErrorCode::InvalidArgument as i32),
            DomOperation::RemoveAttribute => {
                d.set_attr(req.target, first, None)?;
            }
            DomOperation::AppendChild => {
                d.append(req.target, req.related)?;
                reply.effects.scripts = d.script_candidates(req.related, true);
                reply.node = req.related;
            }
            DomOperation::RemoveChild => {
                d.remove(req.target, req.related)?;
                reply.node = req.related;
            }
            DomOperation::DetachNode => {
                if d.detach(req.target)? {
                    reply.node = req.target;
                }
            }
            DomOperation::AdoptNode => {
                d.adopt(req.target, req.related)?;
                reply.node = req.related;
            }
            DomOperation::QuerySelector => {
                reply.node = d.query(req.target, first, req.number != 0)?
            }
            DomOperation::ReadDomStats => {
                reply.ids = d.stats().to_vec();
            }
            DomOperation::DeliverObservers => reply.ids = d.deliver_observers(req.number),
            DomOperation::DisconnectObserver => d.disconnect(req.related),
            DomOperation::TakeObserverRecords => {
                if let Some(record) = d.pop(req.related) {
                    reply.number = record.kind;
                    reply.ids = record.nodes.to_vec();
                    reply.text = record.name;
                }
            }
            DomOperation::CollectGarbage => d.sweep(),
            DomOperation::DocumentUrl => {
                reply.text = d.document_url(req.target).encode_utf16().collect();
            }
        }
        if reply.node != 0
            && matches!(
                req.op,
                DomOperation::AppendChild
                    | DomOperation::RemoveChild
                    | DomOperation::AdoptNode
                    | DomOperation::DetachNode
            )
        {
            let (realm, frames) = d.frame_changes(reply.node);
            if !frames.is_empty() {
                reply.effects.frames = Some((realm, frames));
            }
        }
        if matches!(
            req.op,
            DomOperation::SetAttribute | DomOperation::RemoveAttribute
        ) && d.node(req.target)?.name == "iframe"
            && d.connected(req.target)
        {
            reply.effects.attribute_frame = Some((req.target, String::from_utf16_lossy(first)));
        }
        Ok(reply)
    }
}
