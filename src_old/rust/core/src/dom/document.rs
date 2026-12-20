use super::{Dom, Result, UNSUPPORTED};
use crate::error::ErrorCode;
use url::Url;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Ready {
    Loading,
    Interactive,
    Complete,
}

impl Dom {
    pub(super) fn document_child(&self, doc: u64, tag: &str) -> Result<u64> {
        let node = self.node(doc)?;
        Ok(node
            .children
            .iter()
            .filter_map(|id| self.nodes.get(id))
            .find(|n| n.name == "html")
            .and_then(|html| {
                html.children.iter().copied().find(|id| {
                    let name = self.nodes[id].name.as_str();
                    name == tag || (tag == "body" && name == "frameset")
                })
            })
            .unwrap_or(0))
    }
    pub fn active_document(&self, realm: u64) -> Option<u64> {
        self.active.get(&realm).copied()
    }
    pub fn ready_state(&self, document: u64) -> Result<Ready> {
        Ok(self.node(document)?.ready)
    }
    pub fn set_ready_state(
        &mut self,
        document: u64,
        ready: Ready,
    ) -> std::result::Result<(), ErrorCode> {
        let node = self
            .nodes
            .get_mut(&document)
            .filter(|n| n.kind == 9)
            .ok_or(ErrorCode::StaleDocument)?;
        node.ready = ready;
        Ok(())
    }
    pub fn set_document_url(&mut self, document: u64, url: String) {
        self.urls.insert(document, url);
    }
    pub fn document_url(&self, id: u64) -> &str {
        self.urls.get(&id).map_or("about:blank", String::as_str)
    }
    pub fn document(&mut self, realm: u64, active: bool) -> u64 {
        let doc = self.allocate(9, realm, 0, "#document");
        self.nodes.get_mut(&doc).unwrap().document = doc;
        let html = self.allocate(1, realm, doc, "html");
        let head = self.allocate(1, realm, doc, "head");
        let body = self.allocate(1, realm, doc, "body");
        Self::link(&mut self.nodes, doc, html);
        Self::link(&mut self.nodes, html, head);
        Self::link(&mut self.nodes, html, body);
        if active {
            self.active.insert(realm, doc);
        }
        doc
    }

    pub(super) fn set_title(&mut self, doc: u64, value: &[u16]) -> Result<()> {
        let head = self.document_child(doc, "head")?;
        if head == 0 {
            return Ok(());
        }
        let realm = self.node(doc)?.realm;
        let title = match self
            .node(head)?
            .children
            .iter()
            .find(|id| self.nodes[id].name == "title")
        {
            Some(&id) => id,
            None => {
                let id = self.allocate(1, realm, doc, "title");
                self.append(head, id)?;
                id
            }
        };
        while let Some(&child) = self.node(title)?.children.last() {
            self.remove(title, child)?;
        }
        if !value.is_empty() {
            let text = self.allocate(3, realm, doc, "#text");
            self.nodes.get_mut(&text).unwrap().text = value.to_vec();
            self.append(title, text)?;
        }
        Ok(())
    }
    pub fn text_content(&self, root: u64) -> Result<Vec<u16>> {
        let mut pending = vec![root];
        let mut result = Vec::new();
        while let Some(id) = pending.pop() {
            let node = self.node(id)?;
            if id == root || node.kind != 8 {
                result.extend_from_slice(&node.text);
            }
            pending.extend(node.children.iter().rev());
        }
        Ok(result)
    }
}

pub fn resolve_url(raw: &[u16], base: &[u16]) -> Result<Url> {
    let base = Url::parse(&String::from_utf16_lossy(base)).ok();
    let url = Url::options()
        .base_url(base.as_ref())
        .parse(&String::from_utf16_lossy(raw))
        .map_err(|_| UNSUPPORTED)?;
    if matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
    {
        Ok(url)
    } else {
        Err(UNSUPPORTED)
    }
}
