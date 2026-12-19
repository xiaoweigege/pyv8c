//! Owned command results. Raw pointers and allocation transfer stay in abi/dom.
use super::Dom;
use crate::error::ErrorCode;
command_tags!(DomOperation:u32 {
    CreateDocument = 1,
    CreateElement = 2,
    RetainObject = 3,
    ReleaseObject = 4,
    ReadNodeProperty = 5,
    ReadNodeName = 6,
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
    TextContent = 21,
    DocumentUrl = 25,
    ReadyState = 24,
    SetScriptText = 26,
    ScriptAsync = 27,
    SetScriptAsync = 28,
    ScriptSrc = 29,
    CurrentScript = 30,
    DetachNode = 31,
    DeliverObservers = 34,
});

command_tags!(DomNodeProperty:u64 {
    NodeType = 0,
    OwnerDocument = 1,
    Parent = 2,
    FirstChild = 3,
    LastChild = 4,
    NextSibling = 5,
    PreviousSibling = 6,
    Realm = 7,
    IsConnected = 8,
    FirstElementChild = 9,
    Body = 10,
    Head = 11,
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
            DomOperation::ReadNodeProperty => {
                let n = d.node(req.target)?;
                reply.node = match DomNodeProperty::try_from(req.number).map_err(|e| e as i32)? {
                    DomNodeProperty::NodeType => {
                        reply.number = n.kind;
                        0
                    }
                    DomNodeProperty::OwnerDocument => {
                        if n.kind == 9 {
                            0
                        } else {
                            n.document
                        }
                    }
                    DomNodeProperty::Parent => n.parent,
                    DomNodeProperty::FirstChild => n.children.first().copied().unwrap_or(0),
                    DomNodeProperty::LastChild => n.children.last().copied().unwrap_or(0),
                    DomNodeProperty::NextSibling | DomNodeProperty::PreviousSibling => {
                        if n.parent == 0 {
                            0
                        } else {
                            let siblings = &d.node(n.parent)?.children;
                            let i = n.index;
                            if req.number == DomNodeProperty::NextSibling as u64 {
                                siblings.get(i + 1).copied().unwrap_or(0)
                            } else {
                                i.checked_sub(1).map(|i| siblings[i]).unwrap_or(0)
                            }
                        }
                    }
                    DomNodeProperty::Realm => {
                        reply.number = n.realm;
                        0
                    }
                    DomNodeProperty::IsConnected => {
                        reply.number = u64::from(d.connected(req.target));
                        0
                    }
                    DomNodeProperty::FirstElementChild => n
                        .children
                        .iter()
                        .copied()
                        .find(|id| d.nodes[id].kind == 1)
                        .unwrap_or(0),
                    DomNodeProperty::Body => d.document_child(req.target, "body")?,
                    DomNodeProperty::Head => d.document_child(req.target, "head")?,
                };
            }
            DomOperation::ReadNodeName => {
                let n = d.node(req.target)?;
                let text = if req.number == 1 {
                    n.name.to_ascii_uppercase()
                } else {
                    n.name.clone()
                };
                reply.text = text.encode_utf16().collect();
            }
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
            DomOperation::SetScriptText => {
                d.set_script_text(req.target, first)?;
                reply.effects.scripts = d.script_candidates(req.target, false);
            }
            DomOperation::ScriptAsync => reply.number = u64::from(d.script_async(req.target)?),
            DomOperation::SetScriptAsync => d.set_script_async(req.target, req.number != 0)?,
            DomOperation::CurrentScript => reply.node = d.current_script(req.target),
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
            DomOperation::TextContent => {
                reply.number = u64::from(d.node(req.target)?.kind == 9);
                reply.text = d.text_content(req.target)?;
            }
            DomOperation::ReadyState => {
                use crate::dom::document::Ready;
                let name = match d.ready_state(req.target)? {
                    Ready::Loading => "loading",
                    Ready::Interactive => "interactive",
                    Ready::Complete => "complete",
                };
                reply.text = name.encode_utf16().collect();
            }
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
