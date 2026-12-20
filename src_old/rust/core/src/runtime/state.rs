//! The only mutable coordination boundary for Runtime-owned domains.
use super::lifecycle::{DocumentToken, Handle, ObjectGraph};
use crate::dom::Dom;
use crate::error::ErrorCode;
use crate::resources::websocket::{EventKind, Listener};
use crate::resources::{Job, ResourceProvider, ResourceStats, Resources};
use crate::scheduler::operations::{
    OperationHandle, OperationInfo, OperationStats, OperationStore, Submission, TakenOperation,
};
use crate::scheduler::{Inbox, OperationPort, OperationWaiter, Registration, SchedulerStats};
use std::{collections::HashMap, sync::Arc};

mod documents;
mod navigation;
mod operations;
mod resources;
#[derive(Default)]
pub(crate) struct State {
    pub(crate) fetches: crate::fetch::Fetches,
    pub(crate) timers: crate::scheduler::timers::Timers,
    pub(crate) agents: super::agents::Agents,
    closed: bool,
    inbox: Arc<Inbox>,
    waiters: HashMap<u64, Registration>,
    dom: Dom,
    journeys: navigation::Journeys,
    document_requests: HashMap<(u64, u64), u64>,
    navigation: crate::navigation::Tree,
    pub(super) documents: crate::loading::Documents,
    lifecycle: ObjectGraph,
    operations: OperationStore,
    resources: Resources,
    #[cfg(any(test, feature = "test-probes"))]
    probes: crate::test_support::CounterStore,
}
pub(super) struct Settlement {
    pub registration: Registration,
    pub result: Result<TakenOperation, ErrorCode>,
    pub job: Option<Job>,
}
impl State {
    pub fn group_document(
        &mut self,
        root: Handle,
        session: Arc<crate::resources::http::HttpSession>,
    ) -> Result<DocumentToken, ErrorCode> {
        let profile = self.create_profile(root)?;
        let result = (|| {
            self.attach_http(profile, session)?;
            let page = self.create_page(profile)?;
            self.lifecycle().current_document(page)
        })();
        if result.is_err() {
            self.close_object(profile)?;
        }
        result
    }
    pub fn bind_agent(
        &mut self,
        document: DocumentToken,
        realm: u64,
        tuple: Option<(String, String, u16)>,
        inherit: u64,
    ) -> Result<u64, ErrorCode> {
        self.agents
            .bind(&self.lifecycle, document, realm, tuple, inherit)
    }
    pub fn inbox(&self) -> Arc<Inbox> {
        self.inbox.clone()
    }
    pub fn is_closed(&self) -> bool {
        self.closed
    }
    pub fn dom_mut(&mut self) -> &mut Dom {
        &mut self.dom
    }
    pub fn lifecycle(&self) -> &ObjectGraph {
        &self.lifecycle
    }
    pub fn create_browser(&mut self) -> Result<Handle, ErrorCode> {
        self.lifecycle.create_browser()
    }
    pub fn create_profile(&mut self, parent: Handle) -> Result<Handle, ErrorCode> {
        self.lifecycle.create_profile(parent)
    }
    pub fn create_page(&mut self, parent: Handle) -> Result<Handle, ErrorCode> {
        self.lifecycle.create_page(parent)
    }
    pub fn bind_realm(&mut self, token: DocumentToken, realm: u64) -> Result<(), ErrorCode> {
        self.lifecycle.bind_realm(token, realm)
    }
    pub fn unbind_realm(&mut self, token: DocumentToken, realm: u64) -> Result<(), ErrorCode> {
        self.lifecycle.unbind_realm(token, realm)
    }
    pub fn replace_document(
        &mut self,
        expected: DocumentToken,
    ) -> Result<DocumentToken, ErrorCode> {
        let token = self.lifecycle.replace_document(expected)?;
        self.sweep_operations();
        Ok(token)
    }
    pub fn close_object(&mut self, object: Handle) -> Result<(), ErrorCode> {
        let retires_profiles = self.lifecycle.info(object).is_ok_and(|info| {
            info.kind == super::lifecycle::ObjectKind::Profile as u32
                || info.kind == super::lifecycle::ObjectKind::Browser as u32
        });
        self.lifecycle.close(object)?;
        if retires_profiles {
            self.resources.retire_profiles(&self.lifecycle);
        }
        self.sweep_operations();
        Ok(())
    }
    pub fn close(&mut self) {
        self.inbox.close();
        self.operations
            .cancel_all(&self.lifecycle, self.operations.now_ns());
        self.timers = Default::default();
        self.agents = Default::default();
        self.navigation = Default::default();
        self.documents = Default::default();
        self.document_requests.clear();
        self.dom.clear();
        self.lifecycle.clear();
        #[cfg(any(test, feature = "test-probes"))]
        self.probes.clear();
        self.closed = true;
    }
    #[cfg(any(test, feature = "test-probes"))]
    pub fn probes_mut(&mut self) -> &mut crate::test_support::CounterStore {
        &mut self.probes
    }
}
