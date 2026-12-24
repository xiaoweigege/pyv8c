//! A navigation keeps the same operation ticket and absolute deadline across
//! HTTP, engine commit, parser tasks, load barriers and the final callbacks.
use super::{Error, Job, Message, Operation, OperationId, Owner, Reply, State, Work};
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
        if let Some(old) = old {
            old.slot.complete(Err(Error::Closed));
        }
        // Network completion only enqueues a commit. All calls to the engine
        // and their completion notifications remain on the owning thread.
        let weak = Arc::downgrade(&self.state);
        let token = cancel.clone();
        let submission = Document::submit(&self.network, url, deadline, cancel, move |result| {
            let Some(shared) = weak.upgrade() else {
                return;
            };
            let state = shared.lock().unwrap();
            if !state.current(id) {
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
                    if state
                        .pending
                        .as_ref()
                        .is_some_and(|send| send.send(Message::Job(job)).is_ok())
                    {
                        return;
                    }
                    Error::Closed
                }
            };
            drop(state);
            State::abort(&shared, id, error);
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
