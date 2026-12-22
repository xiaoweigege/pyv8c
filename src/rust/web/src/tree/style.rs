//! Document-owned CSSOM and layout. Wrappers keep node identities, never a copy
//! of computed style. Both geometry and resolved values use the same flush.
mod cascade;
mod cssom;
mod layout;
mod media;
mod sheet;
pub(super) mod values;
mod view;
pub(super) use media::Device;
use sheet::Sheet;
pub use view::{Reply, View, signature};

use super::{NodeId, Tree};
use std::collections::{BTreeMap, HashMap};
type Properties = BTreeMap<String, String>;

#[derive(Default, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
}

#[derive(Default, Copy, Clone)]
pub struct Geometry {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub offset_left: f32,
    pub offset_top: f32,
    pub offset_width: f32,
    pub offset_height: f32,
    pub content_width: f32,
    pub content_height: f32,
    pub client_width: f32,
    pub client_height: f32,
    pub client_left: f32,
    pub client_top: f32,
    pub scroll_width: f32,
    pub scroll_height: f32,
    pub offset_parent: Option<NodeId>,
}
// A CSSOM mutation keeps declaration order, while parsing a new attribute
// groups !important entries last. Do not feed reflected text back into CSSOM.
#[derive(Default, Clone)]
pub(super) struct InlineStyle(std::cell::OnceCell<Box<cssom::Declaration>>);
impl super::LiveNode {
    fn inline_style(&self) -> Option<&cssom::Declaration> {
        let source = self.attr("style")?;
        Some(
            self.inline
                .0
                .get_or_init(|| Box::new(cssom::Declaration::parse(source))),
        )
    }
}
struct Snapshot {
    viewport: Viewport,
    styles: HashMap<NodeId, Properties>,
    boxes: HashMap<NodeId, Geometry>,
}
#[derive(Default)]
pub(super) struct State {
    current: Option<Box<Snapshot>>,
    sheets: HashMap<NodeId, Sheet>,
}
impl Tree {
    pub(super) fn invalidate_style(&mut self, id: NodeId) {
        let doc = self[id].document;
        self.clear_layout(doc);
    }
    pub(super) fn invalidate_sheet(&mut self, id: NodeId) {
        let doc = self[id].document;
        let sheet = match self[id].kind {
            3 => self[id].parent,
            1 => Some(id),
            _ => None,
        }
        .filter(|&n| self[n].name == "style");
        let Some(document) = self.documents.get_mut(&doc) else {
            return;
        };
        document.style.current = None;
        if let Some(sheet) = sheet {
            document.style.sheets.remove(&sheet);
        }
    }
    pub fn clear_layout(&mut self, document: NodeId) {
        if let Some(doc) = self.documents.get_mut(&document) {
            doc.style.current = None;
        }
    }
    fn flush(&mut self, id: NodeId, viewport: Option<Viewport>) -> Option<&Snapshot> {
        let viewport = viewport?;
        let doc = self[id].document;
        if self
            .documents
            .get(&doc)?
            .style
            .current
            .as_ref()
            .is_none_or(|s| s.viewport != viewport)
        {
            // A CSSOM wrapper and a new cascade read the very same parsed rules.
            let missing: Vec<_> = self
                .style_nodes(doc)
                .filter(|id| !self.documents[&doc].style.sheets.contains_key(id))
                .collect();
            for id in missing {
                self.sheet(id);
            }
            let mut styles = cascade::compute(self, doc, viewport);
            let boxes = layout::solve(self, doc, viewport, &mut styles);
            self.documents.get_mut(&doc)?.style.current = Some(Box::new(Snapshot {
                viewport,
                styles,
                boxes,
            }));
        }
        self.documents.get(&doc)?.style.current.as_deref()
    }
    pub fn geometry(&mut self, id: NodeId, viewport: Option<Viewport>) -> Option<Geometry> {
        self.flush(id, viewport)?.boxes.get(&id).copied()
    }
}
