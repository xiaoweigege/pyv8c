//! Owner-side document coordination. Never call the host under State's lock.
use super::{Runtime, host_actions::Outcome, web::WebHost};
use crate::{
    error::ErrorCode,
    loading::{Action, Fetch},
    navigation::Decision,
};

pub(crate) trait DocumentHost {
    fn execute(&self, realm: u64, action: Action) -> Outcome;
    fn fetch(&self, realm: u64, deadline: u64, fetch: &Fetch) -> Result<u64, i32>;
    fn queue(&self, realm: u64, deadline: u64) -> i32;
    fn cancel(&self, requests: &[u64]) -> i32;
}

pub(crate) enum Turn {
    Schedule,
    Resume,
    Retire,
}

impl Runtime {
    pub(crate) fn start_fetch(
        &self,
        host: &impl DocumentHost,
        realm: u64,
        deadline: u64,
        fetch: Fetch,
    ) -> i32 {
        let node = fetch.node;
        let request = match host.fetch(realm, deadline, &fetch) {
            Ok(request) => request,
            Err(_) => {
                return self.access(false, |s| {
                    s.document_response(realm, node, 0, &[], &[])
                        .map_or_else(|e| e as i32, |_| 0)
                });
            }
        };
        let status = self.access(false, |s| {
            s.bind_document_request(realm, node, request)
                .map_or_else(|e| e as i32, |_| 0)
        });
        if status != 0 {
            host.cancel(&[request]);
        }
        status
    }
    pub(crate) fn start_document(
        &self,
        host: &impl WebHost,
        realm: u64,
        document: u64,
        mut deadline: u64,
    ) -> i32 {
        let mut requests = Vec::new();
        let status = self.access(false, |s| {
            deadline = match s.document_deadline(deadline) {
                Ok(d) => d,
                Err(e) => return e as i32,
            };
            match s.begin_document(realm, document, deadline) {
                Ok(items) => {
                    requests = items;
                    0
                }
                Err(e) => e as i32,
            }
        });
        if status != 0 {
            return self.finish_document(host, realm, status, true);
        }
        for fetch in requests {
            let status = self.start_fetch(host, realm, deadline, fetch);
            if status != 0 {
                return self.finish_document(host, realm, status, false);
            }
        }
        self.drive_document(host, realm, Turn::Schedule)
    }
    pub(crate) fn drive_document(&self, host: &impl WebHost, realm: u64, turn: Turn) -> i32 {
        match turn {
            Turn::Retire => {
                return self.finish_document(host, realm, ErrorCode::StaleDocument as i32, false);
            }
            Turn::Resume => match self.run_document(realm, |action| match action {
                Action::AttachFrame(node) => {
                    if self.update_frames(host, realm, &[node]) == 0 {
                        Outcome::Completed
                    } else {
                        Outcome::HostFailure
                    }
                }
                _ => host.execute(realm, action),
            }) {
                Ok(true) => return self.finish_document(host, realm, 0, false),
                Err(e) => return self.finish_document(host, realm, e as i32, false),
                Ok(false) => {}
            },
            Turn::Schedule => {}
        }
        let mut deadline = 0;
        let mut status = self.access(false, |s| match s.document_turn(realm) {
            Ok(d) => {
                deadline = d;
                0
            }
            Err(e) => e as i32,
        });
        if status == 0 && deadline != 0 {
            status = host.queue(realm, deadline);
        }
        if status != 0 {
            return self.finish_document(host, realm, status, false);
        }
        0
    }
    // A failed begin may own a waiter before a Load exists. Otherwise a missing
    // load means a nested retirement already consumed the completion.
    pub(crate) fn finish_document(
        &self,
        host: &impl WebHost,
        realm: u64,
        status: i32,
        failed_begin: bool,
    ) -> i32 {
        let mut claimed = failed_begin;
        let mut requests = Vec::new();
        let mut notify = None;
        let mut error = self.access(false, |s| {
            if !failed_begin && !s.documents.loads.contains_key(&realm) {
                return 0;
            }
            claimed = true;
            let end = s.end_document(realm, status != 0);
            if !matches!(end, Ok((true, _))) {
                requests = s.take_document_requests(realm);
            }
            match end {
                Ok((_, plan)) => {
                    if plan.decision == Decision::Notify {
                        notify = Some((plan.parent, plan.node));
                    }
                    0
                }
                Err(e) => e as i32,
            }
        });
        if !claimed {
            return error;
        }
        if !requests.is_empty() {
            let result = host.cancel(&requests);
            if error == 0 {
                error = result;
            }
        }
        let completed = host.effect(super::web::Effect::ReleaseEvents, realm);
        if error == 0 {
            error = completed;
        }
        let settled = self.access(false, |state| {
            state.settle_document(realm, if status != 0 { status } else { error });
            0
        });
        if error == 0 {
            error = settled;
        }
        if error == 0
            && let Some((parent, node)) = notify
        {
            host.execute(parent, Action::Load(node));
        }
        error
    }
}
