use super::*;
impl State {
    pub fn bind_document_request(
        &mut self,
        realm: u64,
        node: u64,
        request: u64,
    ) -> Result<(), ErrorCode> {
        if request == 0 || !self.documents.loads.contains_key(&realm) {
            return Err(ErrorCode::StaleDocument);
        }
        match self.document_requests.entry((realm, node)) {
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(request);
            }
            _ => return Err(ErrorCode::AlreadySettled),
        }
        Ok(())
    }

    pub fn take_document_requests(&mut self, realm: u64) -> Vec<u64> {
        let mut requests = Vec::new();
        self.document_requests.retain(|&(owner, _), request| {
            if owner == realm {
                requests.push(*request);
            }
            owner != realm
        });
        requests
    }

    pub fn end_document(
        &mut self,
        realm: u64,
        cancel: bool,
    ) -> Result<(bool, crate::navigation::Plan), ErrorCode> {
        let now = self.operation_now_ns();
        let (notify, keep) = {
            let (dom, docs) = (&mut self.dom, &mut self.documents);
            docs.end(dom, realm, cancel, now)?
        };
        let plan = if notify {
            self.navigation.loaded(&mut self.documents, realm, !cancel)
        } else {
            crate::navigation::Plan::default()
        };
        Ok((keep, plan))
    }

    pub fn begin_document(
        &mut self,
        realm: u64,
        document: u64,
        deadline: u64,
    ) -> Result<Vec<crate::loading::Fetch>, ErrorCode> {
        if self.documents.loads.contains_key(&realm)
            || self.dom.active_document(realm) != Some(document)
        {
            return Err(ErrorCode::StaleDocument);
        }
        let doc = self.navigation.document(realm)?;
        let body = std::mem::take(&mut doc.body);
        let (load, requests) = crate::loading::Load::begin(
            &mut self.dom,
            document,
            doc.url.clone(),
            &mut doc.base,
            &String::from_utf8_lossy(&body),
            doc.scripts,
            deadline,
        )?;
        self.documents.loads.insert(realm, load);
        Ok(requests)
    }
    pub fn prepare_script(
        &mut self,
        node: u64,
    ) -> Result<Option<(u64, crate::loading::Preparation)>, ErrorCode> {
        let Some(owner) = self
            .dom
            .node(node)
            .ok()
            .and_then(|n| self.dom.node(n.document).ok())
        else {
            return Ok(None);
        };
        let realm = owner.realm;
        if self.inbox.close_requested() || self.dom.active_document(realm) != Some(owner.document) {
            return Ok(None);
        }
        let now = self.operation_now_ns();
        let doc = self.navigation.document(realm)?;
        Ok(self
            .documents
            .prepare(
                &mut self.dom,
                realm,
                node,
                &crate::loading::ScriptContext {
                    url: &doc.url,
                    base: &doc.base,
                    scripts: doc.scripts,
                },
                now,
            )?
            .map(|p| (realm, p)))
    }
    pub fn script_src(&mut self, node: u64) -> Result<String, i32> {
        let el = self.dom.node(node)?;
        let Some(raw) = el.attrs.get("src") else {
            return Ok(String::new());
        };
        let realm = self.dom.node(el.document)?.realm;
        let base = self
            .navigation
            .document(realm)
            .map(|d| d.base.as_str())
            .unwrap_or("");
        Ok(
            crate::dom::document::resolve_url(raw, &base.encode_utf16().collect::<Vec<_>>())
                .map(Into::into)
                .unwrap_or_else(|_| String::from_utf16_lossy(raw)),
        )
    }
    pub(in crate::runtime) fn active_load(
        &mut self,
        realm: u64,
    ) -> Result<&mut crate::loading::Load, ErrorCode> {
        let load = self
            .documents
            .loads
            .get_mut(&realm)
            .ok_or(ErrorCode::StaleDocument)?;
        if self.dom.active_document(realm) != Some(load.document) {
            return Err(ErrorCode::StaleDocument);
        }
        Ok(load)
    }
    pub fn document_response(
        &mut self,
        realm: u64,
        node: u64,
        status: u32,
        url: &[u8],
        body: &[u8],
    ) -> Result<(), ErrorCode> {
        self.document_requests.remove(&(realm, node));
        self.active_load(realm)?.receive(node, status, url, body)
    }
    pub fn document_turn(&mut self, realm: u64) -> Result<u64, ErrorCode> {
        if !self.documents.loads.contains_key(&realm) {
            return Ok(0);
        }
        let now = self.operation_now_ns();
        self.active_load(realm)?.take_turn(now)
    }
    pub fn document_parts(&mut self) -> (&mut Dom, &mut crate::loading::Documents) {
        (&mut self.dom, &mut self.documents)
    }
}

impl State {
    pub fn run_dom(
        &mut self,
        cmd: crate::dom::command::Command<'_>,
    ) -> Result<crate::dom::command::Output, i32> {
        use crate::dom::command::{DomOperation, Output};
        if cmd.op == DomOperation::ScriptSrc {
            return Ok(Output {
                text: self.script_src(cmd.target)?.encode_utf16().collect(),
                ..Default::default()
            });
        }
        self.dom.run_dom(cmd)
    }
}
