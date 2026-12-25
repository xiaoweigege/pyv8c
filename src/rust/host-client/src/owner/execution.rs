//! Only the owner runs engine code. Claim and disarm the interrupt under the
//! submission lock, including on unwind. Notify subscribers after unlocking.
use super::{Error, Job, Message, OperationId, Session, Settings, Shared, State, Work, resources};
#[cfg(feature = "navigation")]
use super::{Load, blank_snapshot};
use crate::{
    engine::{TaskError, TaskWait},
    platform::Clock,
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{MutexGuard, mpsc},
    time::{Duration, Instant},
};

fn execute<'a, T>(
    shared: &'a Shared,
    mut state: MutexGuard<'a, State>,
    session: &Session,
    id: OperationId,
    run: impl FnOnce() -> T,
) -> (std::thread::Result<T>, MutexGuard<'a, State>) {
    state.active = Some((id, session.interrupt()));
    drop(state);
    let outcome = catch_unwind(AssertUnwindSafe(run));
    let mut state = shared.lock().unwrap();
    state.active = None;
    session.reset();
    (outcome, state)
}

pub(super) fn run(
    receive: &mpsc::Receiver<Message>,
    session: &Session,
    shared: &Shared,
    settings: &Settings,
) {
    while let Some(job) = next_job(receive, session, shared, settings) {
        let mut state = shared.lock().unwrap();
        if state.pending.is_none() {
            break;
        }
        if !state.jobs.contains_key(&job.id) {
            continue;
        }
        if job.deadline.is_some_and(|end| end <= Instant::now()) {
            drop(state);
            State::abort(shared, job.id, Error::Timeout);
            continue;
        }
        // A trace command does not run JS. Claim its recipient before close can
        // intervene, without registering an interrupt for this operation.
        let (outcome, waiting) = if let Work::Trace(command) = job.work {
            let waiting = state.jobs.remove(&job.id);
            drop(state);
            (
                catch_unwind(AssertUnwindSafe(|| {
                    session.trace(&command).map_err(Error::Failed)
                })),
                waiting,
            )
        } else {
            let (outcome, mut state) = execute(shared, state, session, job.id, || match job.work {
                Work::Script(source, filename) => session
                    .evaluate(&source, filename.as_deref().unwrap_or_default())
                    .map_err(Error::Failed),
                Work::Trace(_) => unreachable!(),
                Work::Diagnostics(reset) => session.diagnostics(reset).map_err(Error::Failed),
                #[cfg(feature = "navigation")]
                Work::Commit(document, cancel, started) => {
                    let load = Load::commit(
                        session,
                        job.id,
                        *document,
                        &cancel,
                        started,
                        job.deadline.unwrap(),
                    )?;
                    State::committed(shared, Some(load));
                    Ok(String::new())
                }
                #[cfg(feature = "navigation")]
                Work::Replace => {
                    session
                        .commit(blank_snapshot(), Duration::ZERO)
                        .map_err(Error::Failed)?;
                    let old = shared.lock().unwrap().cancel_navigation();
                    if let Some(old) = old {
                        old.complete(Err(Error::Closed));
                    }
                    let generation = State::committed(shared, None);
                    Ok(generation.to_string())
                }
            });
            #[cfg(feature = "navigation")]
            let waiting = if state.current(job.id) {
                // Commit installed the snapshot but the document is still
                // loading. Only TaskWait::Loaded may succeed.
                if state.loading.as_ref().is_some_and(|load| load.id == job.id) {
                    None
                } else {
                    state.navigation = None;
                    state.jobs.remove(&job.id)
                }
            } else {
                state.jobs.remove(&job.id)
            };
            #[cfg(not(feature = "navigation"))]
            let waiting = state.jobs.remove(&job.id);
            (outcome, waiting)
        };
        if let (Some(_), Ok(Err(error))) = (&settings.logs, &outcome) {
            tracing::warn!(
                operation_id = job.id.0,
                error = %error,
                "runtime.host_operation_failed"
            );
        }
        let Ok(result) = outcome else {
            State::stop(shared);
            if let Some(waiting) = waiting {
                waiting.complete(Err(Error::Failed("Page owner panicked".to_owned())));
            }
            break;
        };
        if let Some(waiting) = waiting {
            waiting.complete(if job.deadline.is_some_and(|end| end <= Instant::now()) {
                Err(Error::Timeout)
            } else {
                result
            });
        }
    }
}

// Engine tasks are local to this thread. New host work and shutdown wake the
// existing channel; no helper thread posts engine jobs or stale wakeups.
pub(super) fn next_job(
    receive: &mpsc::Receiver<Message>,
    session: &Session,
    shared: &Shared,
    settings: &Settings,
) -> Option<Job> {
    loop {
        let message = next_message(receive, session, shared, settings)?;
        match message {
            Message::Wake(notice) => {
                // Clear before inspecting the engine. A concurrent publication
                // after this point must enqueue another wake, never get lost.
                notice
                    .pending
                    .store(false, std::sync::atomic::Ordering::Release);
                continue;
            }
            Message::Job(job) => return Some(job),
            #[cfg(feature = "navigation")]
            Message::CancelLoad(id) => {
                let mut state = shared.lock().unwrap();
                if state.loading.as_ref().is_some_and(|load| load.id == id) {
                    state.loading = None;
                    drop(state);
                    session.cancel_load();
                }
            }
            #[cfg(feature = "navigation")]
            Message::Resource(delivery) => {
                if !delivery.finish(session, shared) {
                    State::stop(shared);
                    return None;
                }
            }
        }
    }
}

fn next_message(
    receive: &mpsc::Receiver<Message>,
    session: &Session,
    shared: &Shared,
    settings: &Settings,
) -> Option<Message> {
    let mut ran_task = false;
    loop {
        let delay = match session.task_wait() {
            TaskWait::Exit => return None,
            TaskWait::Idle => return receive.recv().ok(),
            #[cfg(feature = "navigation")]
            TaskWait::Loaded => {
                State::loaded(shared);
                continue;
            }
            TaskWait::Resources => {
                if !resources::drain(session, shared, settings) {
                    State::stop(shared);
                    return None;
                }
                continue;
            }
            TaskWait::Deadline(delay) => delay,
        };
        if !delay.is_zero() {
            match receive.recv_timeout(delay) {
                Ok(job) => return Some(job),
                Err(mpsc::RecvTimeoutError::Disconnected) => return None,
                Err(mpsc::RecvTimeoutError::Timeout) => continue, // Recheck the engine clock.
            }
        }
        // After each host command a ready task gets first turn, then offer
        // the channel a turn before selecting another ready task.
        if ran_task {
            match receive.try_recv() {
                Ok(job) => return Some(job),
                Err(mpsc::TryRecvError::Disconnected) => return None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if !run_task(
            session,
            shared,
            &settings.clock,
            settings.logs.is_some(),
            None,
        ) {
            State::stop(shared);
            return None;
        }
        ran_task = true;
    }
}

pub(super) fn run_task(
    session: &Session,
    shared: &Shared,
    clock: &Clock,
    logs_present: bool,
    entry: Option<(&[u8], &str)>,
) -> bool {
    let mut state = shared.lock().unwrap();
    #[cfg(feature = "navigation")]
    let loading = state.loading.as_ref().map(|load| (load.id, load.deadline));
    #[cfg(not(feature = "navigation"))]
    let loading: Option<(OperationId, Instant)> = None;
    let (id, deadline, watch) = if let Some((id, deadline)) = loading {
        // Never start JS after cancellation, even when the wakeup is queued
        // behind a delivery. Reuse goto's original watchdog through load.
        if !state.jobs.contains_key(&id) {
            return true;
        }
        if Instant::now() >= deadline {
            drop(state);
            State::abort(shared, id, Error::Timeout);
            return true;
        }
        (id, deadline, None)
    } else {
        let deadline = Instant::now() + Duration::from_secs(30);
        let Ok(id) = state.ticket() else { return false };
        let Ok(watch) = State::watch(shared, clock, id, deadline, |shared, id| {
            shared.lock().unwrap().interrupt(id);
        }) else {
            return false;
        };
        (id, deadline, Some(watch))
    };
    let (result, state) = execute(shared, state, session, id, || session.run_task(entry));
    let closed = state.pending.is_none();
    drop(state);
    drop(watch);
    let message = match result {
        Ok(Ok(())) => return !closed,
        Ok(Err(TaskError::Terminated)) if closed => return false,
        Ok(Err(TaskError::Terminated)) if loading.is_some() => {
            let cause = if Instant::now() >= deadline {
                Error::Timeout
            } else {
                Error::Failed("JavaScript execution was terminated".into())
            };
            State::abort(shared, id, cause);
            return true;
        }
        Ok(Err(TaskError::Terminated)) if Instant::now() >= deadline => "callback timed out",
        Ok(Err(TaskError::Terminated)) => "JavaScript execution was terminated",
        Ok(Err(TaskError::Failed(ref error))) => error,
        Err(_) => return false,
    };
    if logs_present {
        tracing::warn!(
            operation_id = id.0,
            during_navigation = loading.is_some(),
            error = message,
            "runtime.task_failed"
        );
    } else {
        use std::io::Write;
        let _ = writeln!(std::io::stderr().lock(), "pyv8c task: {message}");
    }
    !closed && entry.is_none()
}
