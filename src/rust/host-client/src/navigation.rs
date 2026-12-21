//! A navigation keeps the same operation ticket and absolute deadline across
//! HTTP, engine commit, parser tasks, load barriers and the final callbacks.
use crate::{engine::Session, owner::Error};
use pyv8c_core::{Cancel, Document};
use std::time::Instant;

pub(crate) struct Load {
    pub id: u64,
    pub deadline: Instant,
    pub url: String,
}

impl Load {
    pub fn commit(
        session: &Session,
        id: u64,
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
