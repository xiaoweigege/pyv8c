//! One page or dedicated worker owner. The active interrupt is published and retired under the
//! same lock as submission/close. Never hold that lock across V8 or I/O.
mod resources;
#[cfg(feature = "navigation")]
mod worker;

#[cfg(feature = "navigation")]
use crate::navigation::Load;
use crate::{
    Override,
    engine::{Interrupt, Session, TaskError, TaskWait},
    in_callback,
    logging::LogContext,
    operation::{Operation, Slot},
    platform::{Clock, Watch},
};
#[cfg(feature = "navigation")]
use pyv8c_core::{Cancel, Document, Request, Response, Session as Network};
#[cfg(not(feature = "navigation"))]
type Network = std::convert::Infallible;
use std::{
    collections::HashMap,
    ffi::CString,
    sync::{Arc, Mutex, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[derive(Debug, Clone)]
pub enum Error {
    Closed,
    StaleDocument,
    Timeout,
    Failed(String),
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Closed => f.write_str("owner is closed"),
            Self::StaleDocument => f.write_str("document is stale"),
            Self::Timeout => f.write_str("operation timed out"),
            Self::Failed(message) => f.write_str(message),
        }
    }
}
impl std::error::Error for Error {}
type Reply = Result<String, Error>;
type Shared = Arc<Mutex<State>>;
// A wake from another Isolate never owns the channel. Removing pending on
// shutdown still disconnects an idle receiver even with live endpoints.
pub(crate) struct Wake(std::sync::Weak<mpsc::Sender<Message>>);
impl Wake {
    pub(crate) fn send(&self) {
        if let Some(sender) = self.0.upgrade() {
            let _ = sender.send(Message::Wake);
        }
    }
}
#[derive(Clone)]
struct Settings {
    clock: Clock,
    idl: Arc<[u8]>,
    environment: Option<CString>,
    #[cfg(feature = "navigation")]
    network: Option<Network>,
    pub(crate) logs: Option<Arc<LogContext>>,
}

enum Message {
    Wake,
    Job(Job),
    #[cfg(feature = "navigation")]
    Resource(resources::Delivery),
    #[cfg(feature = "navigation")]
    CancelLoad(u64),
}
struct Job {
    id: u64,
    work: Work,
    deadline: Option<Instant>,
}
enum Work {
    Script(String, Option<String>),
    Diagnostics(bool),
    Trace(String),
    #[cfg(feature = "navigation")]
    Commit(Box<Document>, Cancel, Instant),
    #[cfg(feature = "navigation")]
    Replace,
}
struct Waiting {
    slot: Arc<Slot<String>>,
    _watch: Option<Watch>,
}
#[cfg(feature = "navigation")]
struct RequestTicket {
    cancel: Cancel,
    deadline: Instant,
    slot: Arc<Slot<Response>>,
}
#[cfg(feature = "navigation")]
impl RequestTicket {
    fn finish(self, result: Result<Response, Error>) {
        self.slot.complete(if Instant::now() >= self.deadline {
            Err(Error::Timeout)
        } else {
            result
        });
    }
    fn retire(requests: HashMap<u64, Self>, error: Error) {
        // Stop every transport before notifying even the first subscriber.
        for request in requests.values() {
            request.cancel.cancel();
        }
        for request in requests.into_values() {
            request.finish(Err(error.clone()));
        }
    }
}
#[cfg(feature = "navigation")]
pub(super) struct WorkerOwner {
    pub owner: Shared,
    pub thread: JoinHandle<()>,
}
#[derive(Default)]
pub(crate) struct State {
    pending: Option<Arc<mpsc::Sender<Message>>>,
    active: Option<(u64, Interrupt)>,
    next: u64,
    jobs: HashMap<u64, Waiting>,
    final_trace: Option<Result<String, String>>,
    #[cfg(feature = "navigation")]
    navigation: Option<(u64, Cancel)>,
    #[cfg(feature = "navigation")]
    loading: Option<Load>,
    #[cfg(feature = "navigation")]
    requests: HashMap<u64, RequestTicket>,
    #[cfg(feature = "navigation")]
    generation: u64,
    #[cfg(feature = "navigation")]
    resources: HashMap<u64, resources::Ticket>,
    #[cfg(feature = "navigation")]
    workers: HashMap<u64, WorkerOwner>,
}
impl State {
    fn channel() -> (Shared, mpsc::Receiver<Message>, Wake) {
        let (sender, receive) = mpsc::channel();
        let pending = Arc::new(sender);
        let wake = Wake(Arc::downgrade(&pending));
        let state = Arc::new(Mutex::new(Self {
            pending: Some(pending),
            #[cfg(feature = "navigation")]
            generation: 1,
            ..Self::default()
        }));
        (state, receive, wake)
    }
    #[cfg(feature = "navigation")]
    fn committed(shared: &Shared, load: Option<Load>) -> u64 {
        // Only a successful engine commit retires the previous document.
        // A request either wins the race to deliver, or is removed here.
        let mut state = shared.lock().unwrap();
        state.loading = load;
        if let Some(load) = &state.loading
            && !state.current(load.id)
        {
            // Cancellation can win while the engine installs the new Context.
            state.wake_cancel(load.id);
        }
        state.generation += 1;
        let generation = state.generation;
        state.retire_resources();
        let stale = std::mem::take(&mut state.requests);
        drop(state);
        RequestTicket::retire(stale, Error::StaleDocument);
        generation
    }
    fn ticket(&mut self) -> Result<u64, Error> {
        if in_callback() {
            return Err(Error::Failed(
                "Cannot synchronously reenter an owner callback".into(),
            ));
        }
        if self.pending.is_none() {
            return Err(Error::Closed);
        }
        self.next = self.next.checked_add(1).ok_or(Error::Closed)?;
        Ok(self.next)
    }
    // Dropping a Watch unarms it, but an expiration can already be in
    // flight. The callback must validate the ticket under the owner lock.
    fn watch(
        shared: &Shared,
        clock: &Clock,
        id: u64,
        end: Instant,
        expire: fn(&Shared, u64),
    ) -> Result<Watch, Error> {
        let weak = Arc::downgrade(shared);
        let key = (end, weak.as_ptr() as usize, id);
        clock
            .watch(key, move || {
                if let Some(shared) = weak.upgrade() {
                    expire(&shared, id);
                }
            })
            .ok_or(Error::Closed)
    }
    fn interrupt(&self, ticket: u64) {
        if let Some((id, engine)) = &self.active
            && *id == ticket
        {
            engine.terminate();
        }
    }
    #[cfg(feature = "navigation")]
    fn wake_cancel(&self, id: u64) {
        if let Some(sender) = &self.pending {
            let _ = sender.send(Message::CancelLoad(id));
        }
    }
    #[cfg(feature = "navigation")]
    fn cancel_navigation(&mut self) -> Option<Waiting> {
        let (ticket, cancel) = self.navigation.take()?;
        cancel.cancel();
        self.interrupt(ticket);
        if self.loading.as_ref().is_some_and(|load| load.id == ticket) {
            self.wake_cancel(ticket);
        }
        self.jobs.remove(&ticket)
    }
    #[cfg(feature = "navigation")]
    fn loaded(shared: &Shared) {
        let mut state = shared.lock().unwrap();
        let Some(load) = state.loading.take() else {
            return;
        };
        if !state.current(load.id) {
            return;
        }
        state.navigation = None;
        let waiting = state.jobs.remove(&load.id);
        drop(state);
        if let Some(waiting) = waiting {
            waiting.slot.complete(if Instant::now() >= load.deadline {
                Err(Error::Timeout)
            } else {
                Ok(load.url)
            });
        }
    }
    #[cfg(feature = "navigation")]
    fn current(&self, id: u64) -> bool {
        self.navigation
            .as_ref()
            .is_some_and(|(active, _)| *active == id)
    }
    pub(crate) fn abort(shared: &Shared, id: u64, error: Error) {
        let mut state = shared.lock().unwrap();
        #[cfg(feature = "navigation")]
        if let Some(ticket) = state.requests.remove(&id) {
            drop(state);
            ticket.cancel.cancel();
            return ticket.finish(Err(error));
        }
        #[cfg(feature = "navigation")]
        if state.current(id) {
            let pending = state.cancel_navigation();
            drop(state);
            if let Some(waiting) = pending {
                waiting.slot.complete(Err(error));
            }
            return;
        }
        if let Some(pending) = state.jobs.remove(&id) {
            state.interrupt(id);
            drop(state);
            pending.slot.complete(Err(error));
        }
    }
    fn stop(shared: &Shared) {
        let mut state = shared.lock().unwrap();
        if state.pending.take().is_none() {
            return;
        }
        #[cfg(feature = "navigation")]
        if let Some((_, cancel)) = state.navigation.take() {
            cancel.cancel();
        }
        if let Some((_, engine)) = &state.active {
            engine.terminate();
        }
        let jobs = std::mem::take(&mut state.jobs);
        #[cfg(feature = "navigation")]
        let (requests, resources) = {
            let requests = std::mem::take(&mut state.requests);
            let resources = std::mem::take(&mut state.resources)
                .into_values()
                .collect::<Vec<_>>();
            (requests, resources)
        };
        drop(state);
        #[cfg(feature = "navigation")]
        RequestTicket::retire(requests, Error::Closed);
        #[cfg(feature = "navigation")]
        for resource in resources {
            resource.cancel();
        }
        for waiting in jobs.into_values() {
            waiting.slot.complete(Err(Error::Closed));
        }
    }
}

// Engine tasks are local to this thread. New host work and shutdown wake the
// existing channel; no helper thread posts engine jobs or stale wakeups.
fn next_job(
    receive: &mpsc::Receiver<Message>,
    session: &Session,
    shared: &Shared,
    settings: &Settings,
) -> Option<Job> {
    loop {
        match next_message(receive, session, shared, settings)? {
            Message::Wake => continue,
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
            settings.logs.as_deref(),
            None,
        ) {
            State::stop(shared);
            return None;
        }
        ran_task = true;
    }
}

fn run_task(
    session: &Session,
    shared: &Shared,
    clock: &Clock,
    logs: Option<&LogContext>,
    entry: Option<(&[u8], &str)>,
) -> bool {
    let mut state = shared.lock().unwrap();
    #[cfg(feature = "navigation")]
    let loading = state.loading.as_ref().map(|load| (load.id, load.deadline));
    #[cfg(not(feature = "navigation"))]
    let loading: Option<(u64, Instant)> = None;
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
    state.active = Some((id, session.interrupt()));
    drop(state);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| session.run_task(entry)));
    let closed = {
        let mut state = shared.lock().unwrap();
        state.active = None;
        session.reset();
        state.pending.is_none()
    };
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
    if logs.is_some() {
        tracing::warn!(
            operation_id = id,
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

// Declared before the engine session: drop order ensures the signal follows
// destruction of all V8 handles, even if the worker unwinds.
struct Finished(Arc<Slot<()>>);
impl Drop for Finished {
    fn drop(&mut self) {
        self.0.complete(Ok(()));
    }
}

pub struct Owner {
    state: Shared,
    #[cfg(feature = "navigation")]
    network: Network,
    thread: Mutex<Result<Option<JoinHandle<()>>, String>>,
    stopped: Arc<Slot<()>>,
    clock: Clock,
}
impl Owner {
    pub fn start(
        idl: Arc<[u8]>,
        environment: Option<CString>,
        overrides: Vec<Override>,
        trace: Option<String>,
        network: Option<Network>,
        profile_state: Option<Arc<crate::ProfileState>>,
        logs: Option<Arc<LogContext>>,
    ) -> Result<Self, String> {
        if in_callback() {
            return Err("Cannot start a page from an owner callback".into());
        }
        #[cfg(feature = "navigation")]
        let profile = network.clone().ok_or("Missing Profile network")?;
        #[cfg(not(feature = "navigation"))]
        let _ = &network;
        #[cfg(feature = "navigation")]
        let owner_network = network.clone();
        let clock = Clock::get()?;
        let settings = Settings {
            clock: clock.clone(),
            idl,
            environment,
            #[cfg(feature = "navigation")]
            network: owner_network,
            logs,
        };
        let stopped = Slot::new();
        let signal = stopped.clone();
        let (state, receive, wake) = State::channel();
        let shared = Arc::clone(&state);
        let (ready, result) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("pyv8c-page".into())
            .spawn(move || {
                let dispatch = settings.logs.as_ref().map(|logs| logs.dispatch());
                let _tracing = dispatch.as_ref().map(tracing::dispatcher::set_default);
                let _done = Finished(signal);
                #[cfg(feature = "navigation")]
                let _children = worker::Children(&shared);
                let session = match Session::open(
                    &settings.idl,
                    settings.environment.as_deref(),
                    overrides,
                    None,
                    wake,
                    profile_state,
                    settings.logs.clone(),
                ) {
                    Ok(session) => session,
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                // Deep probes belong to the templates of the first Realm,
                // even when collection starts disabled.
                let mut trace_used = trace.is_some();
                if let Some(command) = trace
                    && let Err(error) = session.trace(&command)
                {
                    let _ = ready.send(Err(error));
                    return;
                }
                #[cfg(feature = "navigation")]
                if let Err(error) = session.commit(blank_snapshot(), Duration::ZERO) {
                    let _ = ready.send(Err(error));
                    return;
                }
                if ready.send(Ok(())).is_err() {
                    return;
                }
                while let Some(job) = next_job(&receive, &session, &shared, &settings) {
                    let trace_waiter = {
                        let mut state = shared.lock().unwrap();
                        if state.pending.is_none() {
                            break;
                        }
                        if !state.jobs.contains_key(&job.id) {
                            continue;
                        }
                        if job.deadline.is_some_and(|end| end <= Instant::now()) {
                            drop(state);
                            State::abort(&shared, job.id, Error::Timeout);
                            continue;
                        }
                        if matches!(&job.work, Work::Trace(_)) {
                            // Drain consumes the batch. Claim its recipient before
                            // releasing the lock so close cannot discard that result.
                            // Queued commands remain cancellable until this point.
                            state.jobs.remove(&job.id)
                        } else {
                            state.active = Some((job.id, session.interrupt()));
                            None
                        }
                    };
                    let outcome =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match job.work {
                            Work::Script(source, filename) => session
                                .evaluate(&source, filename.as_deref().unwrap_or_default())
                                .map_err(Error::Failed),
                            Work::Trace(command) => {
                                trace_used = true;
                                session.trace(&command).map_err(Error::Failed)
                            }
                            Work::Diagnostics(reset) => {
                                session.diagnostics(reset).map_err(Error::Failed)
                            }
                            #[cfg(feature = "navigation")]
                            Work::Commit(document, cancel, started) => {
                                let load = Load::commit(
                                    &session,
                                    job.id,
                                    *document,
                                    &cancel,
                                    started,
                                    job.deadline.unwrap(),
                                )?;
                                State::committed(&shared, Some(load));
                                Ok(String::new())
                            }
                            #[cfg(feature = "navigation")]
                            Work::Replace => {
                                session
                                    .commit(blank_snapshot(), Duration::ZERO)
                                    .map_err(Error::Failed)?;
                                let old = shared.lock().unwrap().cancel_navigation();
                                if let Some(old) = old {
                                    old.slot.complete(Err(Error::Closed));
                                }
                                let generation = State::committed(&shared, None);
                                Ok(generation.to_string())
                            }
                        }));
                    if let (Some(_), Ok(Err(error))) = (&settings.logs, &outcome) {
                        tracing::warn!(
                            operation_id = job.id,
                            error = %error,
                            "runtime.host_operation_failed"
                        );
                    }
                    let waiting = trace_waiter.or_else(|| {
                        let mut state = shared.lock().unwrap();
                        state.active = None;
                        session.reset();
                        #[cfg(feature = "navigation")]
                        if state.current(job.id) {
                            // Commit installed the snapshot but the document is
                            // still loading. Only TaskWait::Loaded may succeed.
                            if state.loading.as_ref().is_some_and(|load| load.id == job.id) {
                                return None;
                            }
                            state.navigation = None;
                        }
                        state.jobs.remove(&job.id)
                    });
                    let Ok(result) = outcome else {
                        State::stop(&shared);
                        if let Some(waiting) = waiting {
                            waiting
                                .slot
                                .complete(Err(Error::Failed("Page owner panicked".to_owned())));
                        }
                        break;
                    };
                    if let Some(waiting) = waiting {
                        waiting.slot.complete(
                            if job.deadline.is_some_and(|end| end <= Instant::now()) {
                                Err(Error::Timeout)
                            } else {
                                result
                            },
                        );
                    }
                }
                // Closing interrupts active JS first. Only the owner may drain
                // the session, before its destruction and the stopped signal.
                if trace_used {
                    let tail = session.trace(r#"{"op":"finish"}"#);
                    shared.lock().unwrap().final_trace = Some(tail);
                }
            })
            .map_err(|e| e.to_string())?;
        let owner = Self {
            state,
            #[cfg(feature = "navigation")]
            network: profile,
            thread: Mutex::new(Ok(Some(thread))),
            clock,
            stopped,
        };
        result.recv().map_err(|e| e.to_string())??;
        Ok(owner)
    }
    pub fn evaluate(
        &self,
        source: String,
        deadline: Option<Instant>,
        filename: Option<String>,
    ) -> Reply {
        self.call(Work::Script(source, filename), deadline)
    }
    pub fn submit(
        &self,
        source: String,
        deadline: Option<Instant>,
        filename: Option<String>,
    ) -> Result<Operation, Error> {
        self.enqueue(Work::Script(source, filename), deadline, true)
    }
    pub fn trace(&self, command: String) -> Reply {
        self.call(Work::Trace(command), None)
    }
    pub fn submit_trace(&self, command: String) -> Result<Operation, Error> {
        self.enqueue(Work::Trace(command), None, false)
    }
    pub fn take_final_trace(&self) -> Result<String, String> {
        self.state
            .lock()
            .unwrap()
            .final_trace
            .take()
            .transpose()
            .map(Option::unwrap_or_default)
    }
    pub fn diagnostics(&self, reset: bool) -> Reply {
        self.call(Work::Diagnostics(reset), None)
    }
    #[cfg(feature = "navigation")]
    pub fn replace_document(&self) -> Result<u64, Error> {
        self.call(Work::Replace, None)?
            .parse()
            .map_err(|_| Error::Failed("Invalid document generation".to_owned()))
    }
    #[cfg(feature = "navigation")]
    pub fn submit_request(
        &self,
        request: Request,
        deadline: Instant,
    ) -> Result<Operation<Response>, Error> {
        let cancel = Cancel::new();
        let slot = Slot::new();
        let id = {
            let mut state = self.state.lock().unwrap();
            let id = state.ticket()?;
            state.requests.insert(
                id,
                RequestTicket {
                    cancel: cancel.clone(),
                    deadline,
                    slot: slot.clone(),
                },
            );
            id
        };
        let weak = Arc::downgrade(&self.state);
        let result = self
            .network
            .submit(request, deadline, cancel, move |result| {
                let Some(shared) = weak.upgrade() else {
                    return;
                };
                let pending = shared.lock().unwrap().requests.remove(&id);
                if let Some(ticket) = pending {
                    ticket.finish(result.map_err(|e| Error::Failed(e.to_string())));
                }
            });
        if let Err(error) = result {
            State::abort(&self.state, id, Error::Failed(error.to_string()));
        }
        Ok(Operation {
            id,
            state: Arc::downgrade(&self.state),
            slot,
        })
    }
    #[cfg(feature = "navigation")]
    pub fn goto(&self, url: &str, deadline: Instant) -> Reply {
        self.submit_navigation(url.to_owned(), deadline)?
            .result_ref(None)
            .cloned()
    }
    #[cfg(feature = "navigation")]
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
    fn call(&self, work: Work, deadline: Option<Instant>) -> Reply {
        let operation = self.enqueue(work, deadline, false)?;
        let result = operation
            .result_ref(deadline.map(|end| end.saturating_duration_since(Instant::now())))
            .cloned();
        if matches!(result, Err(Error::Timeout)) {
            operation.abort(Error::Timeout);
        }
        result
    }
    fn enqueue(
        &self,
        work: Work,
        deadline: Option<Instant>,
        watch: bool,
    ) -> Result<Operation, Error> {
        let mut state = self.state.lock().unwrap();
        let op = self.reserve(&mut state, deadline.filter(|_| watch))?;
        let job = Job {
            id: op.id,
            work,
            deadline,
        };
        let sent = state
            .pending
            .as_ref()
            .is_some_and(|send| send.send(Message::Job(job)).is_ok());
        drop(state);
        if !sent {
            op.cancel();
            return Err(Error::Closed);
        }
        Ok(op)
    }
    fn reserve(&self, state: &mut State, deadline: Option<Instant>) -> Result<Operation, Error> {
        let id = state.ticket()?;
        let timer = deadline
            .map(|end| {
                State::watch(&self.state, &self.clock, id, end, |shared, id| {
                    State::abort(shared, id, Error::Timeout)
                })
            })
            .transpose()?;
        let slot = Slot::new();
        state.jobs.insert(
            id,
            Waiting {
                slot: slot.clone(),
                _watch: timer,
            },
        );
        Ok(Operation {
            id,
            state: Arc::downgrade(&self.state),
            slot,
        })
    }
    pub fn request_close(&self) {
        State::stop(&self.state);
    }
    pub fn close(&self) -> Result<(), String> {
        if in_callback() {
            return Err("Cannot join an owner from its callback".into());
        }
        self.request_close();
        self.stopped
            .wait(Some(Duration::from_secs(5)))
            .map_err(|_| {
                "Page owner has not stopped; a host callback may still be running".to_string()
            })?;
        let mut handle = self.thread.lock().unwrap();
        if let Ok(worker) = &mut *handle
            && let Some(worker) = worker.take()
            && worker.join().is_err()
        {
            *handle = Err("Page owner panicked".into());
        }
        handle.as_ref().map(|_| ()).map_err(Clone::clone)
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        self.request_close();
        if !in_callback() {
            let _ = self.close();
        }
    }
}

#[cfg(feature = "navigation")]
fn blank_snapshot() -> &'static [u8] {
    static BLANK: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    BLANK.get_or_init(Document::initial_snapshot)
}
