//! Classic script preparation. Parser blocking, defer, explicitly ordered
//! dynamic scripts and completion-order scripts have distinct eligibility.
use super::*;

type Source = (String, String);
#[derive(Default)]
pub(super) struct Scripts {
    blocking: Option<Ticket>,
    deferred: VecDeque<Ticket>,
    ordered: VecDeque<Ticket>,
    asynchronous: VecDeque<Ticket>,
    pending: HashMap<Ticket, NodeId>,
    results: HashMap<Ticket, Option<Source>>,
}
impl Scripts {
    pub fn complete(&mut self, ticket: Ticket, source: Option<Source>) {
        if self.blocking != Some(ticket)
            && !self.deferred.contains(&ticket)
            && !self.ordered.contains(&ticket)
        {
            self.asynchronous.push_back(ticket);
        }
        self.results.insert(ticket, source);
    }
    pub fn empty(&self) -> bool {
        self.pending.is_empty()
    }
    pub fn available(&self) -> bool {
        !self.asynchronous.is_empty()
            || self
                .ordered
                .front()
                .is_some_and(|id| self.results.contains_key(id))
    }
    pub fn unblocked(&self) -> bool {
        self.blocking
            .is_none_or(|id| self.results.contains_key(&id))
    }
    pub fn deferred_ready(&self) -> bool {
        self.deferred
            .front()
            .is_none_or(|id| self.results.contains_key(id))
    }
    pub fn next(&mut self, realm: Realm, deferred: bool, run: &mut Run) -> bool {
        let ticket = if let Some(id) = self.blocking.filter(|id| self.results.contains_key(id)) {
            self.blocking = None;
            id
        } else if deferred
            && self
                .deferred
                .front()
                .is_some_and(|id| self.results.contains_key(id))
        {
            self.deferred.pop_front().unwrap()
        } else if self
            .ordered
            .front()
            .is_some_and(|id| self.results.contains_key(id))
        {
            self.ordered.pop_front().unwrap()
        } else if let Some(id) = self.asynchronous.pop_front() {
            id
        } else {
            return false;
        };
        let node = self.pending.remove(&ticket).unwrap();
        run.push(Operation::Release(realm, node, ticket));
        if let Some((url, source)) = self.results.remove(&ticket).flatten() {
            run.push(Operation::Dispatch(realm, node, c"load"));
            run.push(Operation::Script(realm, node, url, source));
        } else {
            run.push(Operation::Dispatch(realm, node, c"error"));
        }
        true
    }
}
impl Session {
    pub(super) fn prepare_script(
        &mut self,
        realm: Realm,
        node: NodeId,
        parser: bool,
        run: &mut Run,
    ) {
        let id = self.allocate_id();
        let service = &mut self.services;
        let tree = &mut service.tree;
        let Some(doc) = service.loading.documents.get_mut(&realm) else {
            return;
        };
        if !tree.connected(node) || tree.document(node) != doc.node || tree.script_started(node) {
            return;
        }
        let kind = tree[node]
            .attr("type")
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if !matches!(
            kind.as_str(),
            "" | "text/javascript"
                | "application/javascript"
                | "application/ecmascript"
                | "text/ecmascript"
                | "application/x-javascript"
        ) {
            return;
        }
        let src = tree[node].attr("src").map(str::to_owned);
        let text = if src.is_none() {
            let text = tree.script_text(node);
            if text.is_empty() {
                return;
            }
            text
        } else {
            String::new()
        };
        tree.mark_script_started(node);
        if !doc.allow_scripts || tree[node].attr("nomodule").is_some() {
            return;
        }
        let Some(src) = src else {
            let url = tree.document_url(doc.node).unwrap_or_default().to_owned();
            run.push(Operation::Script(realm, node, url, text));
            return;
        };
        let scripts = &mut doc.scripts;
        if !tree.script_async(node) {
            if !parser {
                scripts.ordered.push_back(id);
            } else if tree[node].attr("defer").is_some() {
                scripts.deferred.push_back(id);
            } else {
                scripts.blocking = Some(id);
            }
        }
        scripts.pending.insert(id, node);
        run.push(Operation::Retain(realm, node, id));
        let Ok(url) = resolve(&src, Some(&tree.base_uri(node))) else {
            scripts.complete(id, None);
            return;
        };
        match url.scheme() {
            "blob" => {
                let content = self
                    .timelines
                    .get(&realm)
                    .and_then(|t| t.object_urls.acquire(url.as_str()));
                scripts.complete(
                    id,
                    content.map(|blob| {
                        (
                            url.into(),
                            String::from_utf8_lossy(blob.bytes()).into_owned(),
                        )
                    }),
                );
            }
            "http" | "https" if !src.trim().is_empty() => {
                let meta = serde_json::json!({"url":url.as_str(),"destination":"script","referrer":doc.referrer});
                service
                    .loading
                    .requests
                    .insert(id, (realm, Destination::Script));
                service
                    .loading
                    .outgoing
                    .push((id, meta.to_string().into_bytes()));
            }
            _ => scripts.complete(id, None),
        }
    }
}
