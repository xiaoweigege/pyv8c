//! Provider boundary. OperationStore remains the sole request outcome authority.
mod cache;
mod cookies;
pub mod hook;
pub mod http;
pub mod policy;
mod preflight;
pub mod response;
pub(crate) mod view;
pub mod websocket;
pub(crate) fn token(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

use crate::runtime::lifecycle::{Handle, ObjectGraph, ObjectKind};
use crate::{
    error::ErrorCode,
    scheduler::{OperationPort, operations::OperationHandle},
};
use std::{
    collections::HashMap,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Arc,
};

#[derive(Clone)]
pub struct ResourceRequest {
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub policy: policy::Options,
}
// All callbacks are nonblocking owner calls, outside Runtime/Inbox locks.
// Workers retain only owned request data and a cloned completion port.
pub trait ResourceProvider: Send + Sync {
    fn start_socket(
        &self,
        _: ResourceRequest,
        _: &OperationPort,
        _: websocket::Listener,
    ) -> StartResult {
        StartResult {
            error: ErrorCode::NotSupported as i32,
            job: None,
        }
    }
    fn start(&self, request: ResourceRequest, port: &OperationPort) -> StartResult;
    fn close(&self) -> Result<(), i32>;
}
pub trait ResourceJob: Send {
    fn socket(&mut self) -> Option<&mut websocket::SocketJob> {
        None
    }
    fn cancel(&mut self) -> Result<(), i32>;
    fn release(self: Box<Self>) -> Result<(), i32>;
}
pub struct StartResult {
    pub error: i32,
    // Even a failed start may return a partially created job for cleanup.
    pub job: Option<Box<dyn ResourceJob>>,
}
pub struct Job {
    pub control: Box<dyn ResourceJob>,
    pub abort_on_release: bool,
}
#[repr(C)]
#[derive(Default, Clone, Copy, Debug)]
pub struct ResourceStats {
    pub started: u64,
    pub active: u64,
    pub completed: u64,
    pub cancelled: u64,
    pub start_failures: u64,
    pub cleanup_failures: u64,
    pub last_error: i32,
    pub reserved: u32,
}
const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    assert!(size_of::<ResourceStats>() == 56 && align_of::<ResourceStats>() == 8);
    assert!(offset_of!(ResourceStats, started) == 0 && offset_of!(ResourceStats, active) == 8);
    assert!(
        offset_of!(ResourceStats, completed) == 16 && offset_of!(ResourceStats, cancelled) == 24
    );
    assert!(offset_of!(ResourceStats, start_failures) == 32);
    assert!(offset_of!(ResourceStats, cleanup_failures) == 40);
    assert!(
        offset_of!(ResourceStats, last_error) == 48 && offset_of!(ResourceStats, reserved) == 52
    );
};
#[derive(Default)]
pub struct Resources {
    provider: Option<Arc<dyn ResourceProvider>>,
    http: HashMap<u64, Arc<dyn ResourceProvider>>,
    executor: Arc<http::Executor>,
    jobs: HashMap<u64, Job>,
    stats: ResourceStats,
}
#[derive(Default)]
pub struct Shutdown {
    pub provider: Option<Arc<dyn ResourceProvider>>,
    pub executor: Option<Arc<http::Executor>>,
}
impl Resources {
    pub fn install(&mut self, provider: Arc<dyn ResourceProvider>) -> Result<(), ErrorCode> {
        if self.provider.is_some() || !self.http.is_empty() {
            return Err(ErrorCode::AlreadySettled);
        }
        self.provider = Some(provider);
        Ok(())
    }
    pub fn configure_http(
        &mut self,
        profile: Handle,
        client: wreq::Client,
        max_body: usize,
    ) -> Result<(), ErrorCode> {
        if self.provider.is_some() || self.http.contains_key(&profile.id) {
            return Err(ErrorCode::AlreadySettled);
        }
        let provider = self
            .executor
            .provider(client, max_body, Default::default())?;
        self.attach_http(profile, provider)
    }
    pub fn attach_http(
        &mut self,
        profile: Handle,
        provider: Arc<dyn ResourceProvider>,
    ) -> Result<(), ErrorCode> {
        if self.provider.is_some() || self.http.contains_key(&profile.id) {
            return Err(ErrorCode::AlreadySettled);
        }
        self.http.insert(profile.id, provider);
        Ok(())
    }
    pub fn retire_profiles(&mut self, graph: &ObjectGraph) {
        self.http.retain(|&id, _| {
            graph
                .info(Handle {
                    runtime: graph.identity(),
                    id,
                })
                .is_ok()
        });
    }
    pub fn provider(
        &self,
        graph: &ObjectGraph,
        target: Handle,
    ) -> Result<Arc<dyn ResourceProvider>, ErrorCode> {
        if let Some(provider) = &self.provider {
            return Ok(provider.clone());
        }
        if self.http.is_empty() {
            return Err(ErrorCode::NotSupported);
        }
        let info = graph.info(target)?;
        let profile = if info.kind == ObjectKind::Page as u32 {
            info.parent
        } else {
            target
        };
        Ok(self
            .http
            .get(&profile.id)
            .ok_or(ErrorCode::NotSupported)?
            .clone())
    }
    pub fn started(&mut self) {
        self.stats.started += 1;
    }
    pub fn bind(&mut self, operation: OperationHandle, job: Job) {
        assert!(self.jobs.insert(operation.id, job).is_none());
    }
    pub fn socket(
        &mut self,
        operation: OperationHandle,
    ) -> Result<&mut websocket::SocketJob, ErrorCode> {
        self.jobs
            .get_mut(&operation.id)
            .and_then(|job| job.control.socket())
            .ok_or(ErrorCode::InvalidArgument)
    }
    pub fn take(&mut self, operation: OperationHandle) -> Option<Job> {
        self.jobs.remove(&operation.id)
    }
    pub fn take_providers(&mut self) -> Shutdown {
        self.http.clear();
        Shutdown {
            provider: self.provider.take(),
            executor: Some(std::mem::take(&mut self.executor)),
        }
    }
    pub fn start_failed(&mut self, error: i32) {
        self.stats.start_failures += 1;
        self.stats.last_error = error;
    }
    pub fn released(&mut self, cancelled: bool) {
        if cancelled {
            self.stats.cancelled += 1;
        } else {
            self.stats.completed += 1;
        }
    }
    pub fn cleanup_failed(&mut self, error: i32) {
        self.stats.cleanup_failures += 1;
        self.stats.last_error = error;
    }
    pub fn stats(&self) -> ResourceStats {
        ResourceStats {
            active: self.jobs.len() as u64,
            ..self.stats
        }
    }
}
pub fn guarded<T>(operation: impl FnOnce() -> Result<T, i32>) -> Result<T, i32> {
    catch_unwind(AssertUnwindSafe(operation)).unwrap_or(Err(ErrorCode::Panic as i32))
}
pub fn release_job(mut job: Job, cancelled: bool) -> Vec<i32> {
    let mut errors = vec![];
    if cancelled && let Err(error) = guarded(|| job.control.cancel()) {
        errors.push(error);
    }
    if let Err(error) = guarded(|| job.control.release()) {
        errors.push(error);
    }
    errors
}

#[cfg(test)]
mod tests;
