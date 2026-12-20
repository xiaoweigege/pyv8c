use super::{Dom, Result, UNSUPPORTED};
use scraper::{Html, Node};

impl Dom {
    pub fn parse_document(&mut self, document: u64, source: &str) -> Result<Vec<u64>> {
        let realm = self.node(document)?.realm;
        if self.active.get(&realm) != Some(&document) {
            return Err(UNSUPPORTED);
        }
        let parsed = Html::parse_document(source);
        for old in std::mem::take(&mut self.nodes.get_mut(&document).unwrap().children) {
            let n = self.nodes.get_mut(&old).unwrap();
            n.parent = 0;
            n.index = 0;
        }
        let mut pending = vec![(document, *parsed.root_element())];
        let mut resources = Vec::new();
        let mut edges = std::collections::VecDeque::new();
        while let Some((parent, source)) = pending.pop() {
            let id = match source.value() {
                Node::Element(element) => {
                    let id = self.allocate(1, realm, document, element.name());
                    let node = self.nodes.get_mut(&id).unwrap();
                    node.force_async = false;
                    for (name, value) in element.attrs() {
                        node.attrs
                            .insert(name.into(), value.encode_utf16().collect());
                    }
                    if matches!(
                        element.name(),
                        "iframe" | "script" | "img" | "link" | "base"
                    ) {
                        resources.push(id);
                    }
                    pending.extend(source.children().rev().map(|child| (id, child)));
                    id
                }
                Node::Comment(comment) => {
                    let id = self.allocate(8, realm, document, "#comment");
                    self.nodes.get_mut(&id).unwrap().text = comment.encode_utf16().collect();
                    id
                }
                Node::Text(text) => {
                    let id = self.allocate(3, realm, document, "#text");
                    self.nodes.get_mut(&id).unwrap().text = text.encode_utf16().collect();
                    id
                }
                _ => continue,
            };
            // Inline source must be readable by the loader before the script is connected.
            if self.nodes[&parent].name == "script" {
                Self::link(&mut self.nodes, parent, id);
            } else {
                edges.push_back((parent, id));
            }
        }
        self.parsers.insert(document, edges);
        self.sweep();
        Ok(resources)
    }

    pub fn advance_parser(&mut self, document: u64, through: u64, cancel: bool) -> Result<()> {
        if cancel {
            if self.parsers.remove(&document).is_some() {
                self.sweep();
            }
            return Ok(());
        }
        let edges = self.parsers.get_mut(&document).ok_or(UNSUPPORTED)?;
        while let Some((parent, id)) = edges.pop_front() {
            Self::link(&mut self.nodes, parent, id);
            if id == through {
                return Ok(());
            }
        }
        self.parsers.remove(&document);
        Ok(())
    }
}
