//! A navigation keeps the same operation ticket and absolute deadline across
//! HTTP, engine commit, parser tasks, load barriers and the final callbacks.
use super::{Error, Job, Operation, OperationId, Owner, Reply, State, Work};
use crate::engine::Session;
use pyv8c_core::{Cancel, Document};
use std::{sync::Arc, time::Instant};

pub(crate) struct Load {
    pub id: OperationId,
    pub deadline: Instant,
    pub url: String,
}

impl Load {
    pub fn commit(
        session: &Session,
        id: OperationId,
        doc: Document,
        cancel: &Cancel,
        started: Instant,
        deadline: Instant,
    ) -> Result<Self, Error> {
        tracing::debug!(operation_id=id.0,url=%pyv8c_core::diagnostic_url(&doc.url), "navigation.commit.started");
        let snapshot = doc.snapshot();
        if cancel.is_cancelled() {
            return Err(Error::Closed);
        }
        if Instant::now() >= deadline {
            return Err(Error::Timeout);
        }
        session
            .commit(&snapshot, started.elapsed())
            .map_err(Error::Failed)?;
        tracing::debug!(operation_id = id.0, "navigation.document.committed");
        Ok(Self {
            id,
            deadline,
            url: doc.url.clone(),
        })
    }
}

impl Owner {
    pub fn goto(&self, url: &str, deadline: Instant) -> Reply {
        self.submit_navigation(url.to_owned(), deadline)?
            .result_ref(None)
            .cloned()
    }
    pub fn submit_navigation(&self, url: String, deadline: Instant) -> Result<Operation, Error> {
        let started = Instant::now();
        let cancel = Cancel::new();
        let mut state = self.state.lock().unwrap();
        let op = self.reserve(&mut state, Some(deadline))?;
        let old = state.cancel_navigation();
        let id = op.id;
        state.navigation = Some((id, cancel.clone()));
        drop(state);
        let replaced = old.is_some();
        if let Some(old) = old {
            old.complete(Err(Error::Closed));
        }
        // Network completion only enqueues a commit. All calls to the engine
        // and their completion notifications remain on the owning thread.
        let weak = Arc::downgrade(&self.state);
        let token = cancel.clone();
        let dispatch = self.network.log_dispatch();
        tracing::dispatcher::with_default(
            &dispatch,
            || tracing::debug!(operation_id=id.0,url=%pyv8c_core::diagnostic_url(&url),replaced, "navigation.started"),
        );
        let submission = tracing::dispatcher::with_default(&dispatch, || {
            let span = tracing::debug_span!("navigation", operation_id = id.0);
            let _span = span.enter();
            Document::submit(&self.network, url, deadline, cancel, move |result| {
                let Some(shared) = weak.upgrade() else {
                    return;
                };
                let state = shared.lock().unwrap();
                if !state.current(id) {
                    drop(state);
                    tracing::debug!(operation_id = id.0, "navigation.result.discarded");
                    return;
                }
                let error = match result {
                    _ if Instant::now() >= deadline => Error::Timeout,
                    Err(error) => Error::Failed(error.to_string()),
                    Ok(document) => {
                        let job = Job {
                            id,
                            work: Work::Commit(Box::new(document), token, started),
                            deadline: Some(deadline),
                        };
                        if state.send_job(job) {
                            return;
                        }
                        Error::Closed
                    }
                };
                drop(state);
                State::abort(&shared, id, error);
            })
        });
        if let Err(error) = submission {
            let cause = if Instant::now() >= deadline {
                Error::Timeout
            } else {
                Error::Failed(error.to_string())
            };
            op.abort(cause);
        }
        Ok(op)
    }
}
