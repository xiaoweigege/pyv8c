//! All document steps share one deadline and one cancellation token.
use crate::{engine::Session, owner::Error};
use pyv8c_core::{Cancel, Document};
use std::time::Instant;

pub fn commit(
    session: &Session,
    doc: Document,
    cancel: &Cancel,
    started: Instant,
    deadline: Instant,
    committed: impl FnOnce(),
) -> Result<String, Error> {
    let current = || {
        if cancel.is_cancelled() {
            Err(Error::Closed)
        } else if Instant::now() >= deadline {
            Err(Error::Timeout)
        } else {
            Ok(())
        }
    };
    let step = |run: &dyn Fn() -> Result<String, String>| {
        current()?;
        let result = run();
        current()?;
        result.map_err(Error::Failed).map(drop)
    };
    current()?;
    let snapshot = doc.snapshot();
    current()?;
    session
        .commit(&snapshot, started.elapsed())
        .map_err(Error::Failed)?;
    committed();
    step(&|| session.ready(0))?;
    for script in doc.scripts.iter().filter(|s| !s.defer) {
        step(&|| execute(session, script))?;
    }
    step(&|| session.ready(1))?;
    step(&|| session.event(false, c"readystatechange", false))?;
    for script in doc.scripts.iter().filter(|s| s.defer) {
        step(&|| execute(session, script))?;
    }
    step(&|| session.event(false, c"DOMContentLoaded", true))?;
    step(&|| session.ready(2))?;
    step(&|| session.event(false, c"readystatechange", false))?;
    step(&|| session.event(true, c"load", false))?;
    Ok(doc.url.clone())
}

fn execute(session: &Session, script: &pyv8c_core::Script) -> Result<String, String> {
    let error = session.execute(&script.source, &script.url)?;
    if !error.is_empty() {
        eprintln!("{}: {}", script.url, error);
    }
    Ok(String::new())
}
