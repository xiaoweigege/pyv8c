//! Provider calls and cleanup run outside State locks and cannot reenter Runtime.
use super::{Runtime, state::Settlement};
use crate::scheduler::{
    OperationPort, OperationWaiter,
    operations::{OperationHandle, OperationState, Submission},
};
use crate::{
    error::ErrorCode,
    resources::{self, Job, ResourceRequest, StartResult},
};
use std::sync::Arc;

pub(crate) struct ResourceLoad {
    pub operation: OperationHandle,
    pub port: OperationPort,
    pub waiter: Arc<OperationWaiter>,
}
pub(crate) struct ReadyResource {
    pub info: crate::scheduler::operations::OperationInfo,
    pub data: Vec<u8>,
    pub label: Vec<u8>,
}
impl Runtime {
    pub(super) fn provider_call<T>(
        &self,
        operation: impl FnOnce() -> Result<T, i32>,
    ) -> Result<T, i32> {
        struct Guard<'a>(&'a std::cell::Cell<bool>);
        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        self.provider_callback.set(true);
        let _guard = Guard(&self.provider_callback);
        resources::guarded(operation)
    }
    pub(super) fn settle(&self, settled: Vec<Settlement>, shutdown: resources::Shutdown) {
        for item in settled {
            if let Some(mut job) = item.job {
                let cancelled = job.abort_on_release
                    || item
                        .result
                        .as_ref()
                        .map_or(true, |r| r.info.state == OperationState::Cancelled as u32);
                let mut notification_error = None;
                if !cancelled
                    && let Some(socket) = job.control.socket()
                    && let Ok(result) = &item.result
                {
                    use resources::websocket::EventKind;
                    notification_error = self
                        .provider_call(|| {
                            if result.info.error != 0 {
                                (socket.listener)(
                                    result.info.operation,
                                    EventKind::Error,
                                    &result.info.error.to_le_bytes(),
                                );
                            }
                            (socket.listener)(
                                result.info.operation,
                                EventKind::Close,
                                &result.data,
                            );
                            Ok(())
                        })
                        .err();
                }
                let errors = self
                    .provider_call(|| Ok(resources::release_job(job, cancelled)))
                    .unwrap_or_else(|error| vec![error]);
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                state.resource_released(cancelled);
                for error in notification_error.into_iter().chain(errors) {
                    state.cleanup_failed(error);
                }
            }
            if item.registration.deliver_on_owner {
                if let Ok(result) = &item.result {
                    self.ready_resource_results.borrow_mut().insert(
                        item.registration.operation.id,
                        ReadyResource {
                            info: result.info,
                            data: result.data.clone(),
                            label: result.label.as_bytes().to_vec(),
                        },
                    );
                }
                self.ready_resources
                    .borrow_mut()
                    .push_back(item.registration.operation.id);
            }
            item.registration.complete(&self.inbox, item.result);
        }
        // All jobs have been aborted. Drain the I/O workers outside State/Inbox locks.
        drop(shutdown.executor);
        if let Some(provider) = shutdown.provider
            && let Err(error) = self.provider_call(|| provider.close())
        {
            self.state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .cleanup_failed(error);
        }
    }
    pub(super) fn cleanup_failures(&self) -> u64 {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .resource_stats()
            .cleanup_failures
    }
    pub(crate) fn shutdown(&self) -> i32 {
        self.ready_resources.borrow_mut().clear();
        self.ready_resource_results.borrow_mut().clear();
        let status = self.access(true, |state| {
            state.close();
            0
        });
        if status != 0 {
            status
        } else if self.cleanup_failures() != 0 {
            ErrorCode::ProviderFailure as i32
        } else {
            0
        }
    }
    pub(crate) fn page_resource(
        &self,
        target: super::lifecycle::Handle,
        deadline: u64,
        request: ResourceRequest,
        deliver_on_owner: bool,
    ) -> Result<ResourceLoad, i32> {
        let mut submission = None;
        let status = self.access(false, |s| {
            let document = match s.lifecycle().current_document(target) {
                Ok(d) => d,
                Err(e) => return e as i32,
            };
            let deadline_ns = if deliver_on_owner {
                match s.document_deadline(deadline) {
                    Ok(d) => d,
                    Err(e) => return e as i32,
                }
            } else {
                deadline
            };
            submission = Some(Submission {
                target,
                document: Some(document),
                deadline_ns,
                kind: crate::scheduler::operations::OperationKind::Resource,
                label: String::new(),
            });
            0
        });
        if status != 0 {
            return Err(status);
        }
        self.start_routed(
            submission.ok_or(ErrorCode::Panic as i32)?,
            request,
            None,
            deliver_on_owner,
        )
    }
    pub(crate) fn start_resource(
        &self,
        submission: Submission,
        request: ResourceRequest,
        listener: Option<resources::websocket::Listener>,
    ) -> Result<ResourceLoad, i32> {
        self.start_routed(submission, request, listener, false)
    }
    fn start_routed(
        &self,
        submission: Submission,
        request: ResourceRequest,
        listener: Option<resources::websocket::Listener>,
        deliver_on_owner: bool,
    ) -> Result<ResourceLoad, i32> {
        let mut prepared = None;
        let status = self.access(false, |state| {
            let result = (|| {
                let provider = state.provider(submission.target)?;
                let operation = state.submit_operation(submission)?;
                let (port, waiter) = state.watch_operation(operation)?;
                if deliver_on_owner {
                    state.route_to_owner(operation.id)?;
                }
                state.resource_started();
                Ok::<_, ErrorCode>((
                    provider,
                    ResourceLoad {
                        operation,
                        port,
                        waiter,
                    },
                ))
            })();
            match result {
                Ok(value) => {
                    prepared = Some(value);
                    0
                }
                Err(e) => e as i32,
            }
        });
        if status != 0 {
            return Err(status);
        }
        let (provider, load) = prepared.unwrap();
        if !load.port.is_active() {
            return Ok(load);
        }
        let mut start = self
            .provider_call(|| {
                Ok(match listener {
                    Some(listener) => provider.start_socket(request, &load.port, listener),
                    None => provider.start(request, &load.port),
                })
            })
            .unwrap_or_else(|error| StartResult { error, job: None });
        if start.error == 0 && start.job.is_none() {
            start.error = ErrorCode::InvalidArgument as i32;
        }
        let status = self.access(false, |state| {
            if let Some(control) = start.job.take() {
                state.bind_resource(
                    load.operation,
                    Job {
                        control,
                        abort_on_release: start.error != 0,
                    },
                );
            }
            if start.error != 0 {
                state.resource_start_failed(start.error);
                // A startup error wins over an inline queued completion.
                let _ = state.finish_operation(load.operation, start.error, Vec::new());
            }
            0
        });
        if status != 0 {
            return Err(status);
        }
        Ok(load)
    }
}
