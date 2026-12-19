use crate::network::Callbacks;
use crate::{
    errors::{convert, guard},
    extensions::Extension,
};
use pyo3::prelude::*;
use pyv8c_host_client::{Host, initialize, protocol::Status, shutdown};
use std::{
    collections::{BTreeMap, HashMap},
    ffi::CString,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, Weak},
};

pub struct BrowserSession {
    pub host: Arc<Host>,
    owner: Weak<Mutex<Inner>>,
    // None seals registration after Host shutdown, including concurrent Profile registrations.
    callbacks: Mutex<Option<SessionCallbacks>>,
}
#[derive(Default)]
struct SessionCallbacks {
    callbacks: HashMap<u64, Arc<Callbacks>>,
    members: HashMap<u64, ProfileMembers>,
    profiles: HashMap<u64, Py<PyAny>>,
}
#[derive(Default)]
struct ProfileMembers {
    environment: Arc<pyv8c_host_client::Environment>,
    prepared: Option<Arc<[PageEntry]>>,
    fixed: BTreeMap<u32, CString>,
    callbacks: BTreeMap<u32, Arc<Extension>>,
}
type PageEntry = pyv8c_host_client::PageEntry<Extension>;
impl BrowserSession {
    pub fn register(
        &self,
        profile: u64,
        environment: Arc<pyv8c_host_client::Environment>,
        callbacks: Option<Arc<Callbacks>>,
        profile_ref: Py<PyAny>,
    ) -> bool {
        let mut guard = self.callbacks.lock().unwrap_or_else(|e| e.into_inner());
        let Some(owners) = guard.as_mut() else {
            return false;
        };
        owners.members.insert(
            profile,
            ProfileMembers {
                environment,
                ..Default::default()
            },
        );
        owners.profiles.insert(profile, profile_ref);
        if let Some(callbacks) = callbacks {
            owners.callbacks.insert(profile, callbacks);
        }
        true
    }
    pub(crate) fn profile_environment(
        &self,
        profile: u64,
    ) -> pyv8c_host_client::error::Result<Arc<pyv8c_host_client::Environment>> {
        self.callbacks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(|state| state.members.get(&profile))
            .map(|members| members.environment.clone())
            .ok_or_else(closed_error)
    }
    pub(crate) fn configure_members(
        &self,
        profile: u64,
        payload: &str,
    ) -> pyv8c_host_client::error::Result<()> {
        let pending = self.host.fixed_extensions(payload)?;
        let mut guard = self.callbacks.lock().unwrap_or_else(|e| e.into_inner());
        let members = guard
            .as_mut()
            .and_then(|s| s.members.get_mut(&profile))
            .ok_or_else(closed_error)?;
        if members.prepared.is_some() {
            return Err(invalid_error(
                "register IDL members before creating the first page",
            ));
        }
        if pending
            .keys()
            .any(|id| members.fixed.contains_key(id) || members.callbacks.contains_key(id))
        {
            return Err(invalid_error("duplicate IDL member"));
        }
        members.fixed.extend(pending);
        Ok(())
    }
    pub(crate) fn register_member(
        &self,
        profile: u64,
        action: &str,
        name: &str,
        callback: Arc<Extension>,
    ) -> pyv8c_host_client::error::Result<()> {
        let id = self.host.extension_id(action, name)?;
        let mut guard = self.callbacks.lock().unwrap_or_else(|e| e.into_inner());
        let members = guard
            .as_mut()
            .and_then(|s| s.members.get_mut(&profile))
            .ok_or_else(closed_error)?;
        if members.prepared.is_some() {
            return Err(invalid_error(
                "register IDL members before creating the first page",
            ));
        }
        if members.fixed.contains_key(&id) || members.callbacks.contains_key(&id) {
            return Err(invalid_error("duplicate IDL member"));
        }
        members.callbacks.insert(id, callback);
        Ok(())
    }
    pub(crate) fn page_entries(
        &self,
        profile: u64,
    ) -> pyv8c_host_client::error::Result<Arc<[PageEntry]>> {
        let mut guard = self.callbacks.lock().unwrap_or_else(|e| e.into_inner());
        let members = guard
            .as_mut()
            .and_then(|s| s.members.get_mut(&profile))
            .ok_or_else(closed_error)?;
        // The local Arc keeps callback data alive across a concurrent close during page creation.
        if let Some(entries) = &members.prepared {
            return Ok(entries.clone());
        }
        let mut values = BTreeMap::<u32, PageEntry>::new();
        for (id, json, frame) in members.environment.extension_values() {
            values.insert(
                *id,
                PageEntry {
                    id: *id,
                    json: Some(json.clone()),
                    frame_json: frame.clone(),
                    callback: None,
                },
            );
        }
        for (id, json) in std::mem::take(&mut members.fixed) {
            values.insert(
                id,
                PageEntry {
                    id,
                    json: Some(json),
                    frame_json: None,
                    callback: None,
                },
            );
        }
        for (id, callback) in std::mem::take(&mut members.callbacks) {
            values.insert(
                id,
                PageEntry {
                    id,
                    json: None,
                    frame_json: None,
                    callback: Some(callback),
                },
            );
        }
        let entries: Arc<[PageEntry]> = values.into_values().collect();
        members.prepared = Some(entries.clone());
        Ok(entries)
    }
    pub fn hooks(&self, profile: u64) -> Option<Weak<Callbacks>> {
        self.callbacks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()?
            .callbacks
            .get(&profile)
            .map(Arc::downgrade)
    }
    pub fn release_profile(&self, profile: u64) {
        let old = self
            .callbacks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
            .map(|owners| {
                (
                    owners.callbacks.remove(&profile),
                    owners.members.remove(&profile),
                    owners.profiles.remove(&profile),
                )
            });
        drop(old);
    }
    pub fn release_callbacks(&self, py: Python<'_>) {
        let old = self
            .callbacks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(ref old) = old {
            for weak in old.profiles.values() {
                if let Ok(profile) = weak.call0(py)
                    && !profile.is_none(py)
                    && let Ok(profile) = profile.extract::<PyRef<'_, crate::browser::Profile>>(py)
                {
                    profile.release_callbacks(py);
                }
            }
        }
        drop(old);
    }
}
fn invalid_error(message: &str) -> pyv8c_host_client::error::Error {
    pyv8c_host_client::error::Error {
        status: pyv8c_host_client::protocol::Status::InvalidArgument as i32,
        message: message.into(),
    }
}
fn closed_error() -> pyv8c_host_client::error::Error {
    pyv8c_host_client::error::Error {
        status: Status::Closed as i32,
        message: "profile closed".into(),
    }
}
#[pyclass]
pub struct InterpreterState {
    directory: String,
    inner: Arc<Mutex<Inner>>,
    close_done: std::sync::Condvar,
    dispatcher: OnceLock<Arc<crate::async_bridge::Dispatcher>>,
}
struct Inner {
    closed: bool,
    close_complete: bool,
    close_errors: Vec<pyv8c_host_client::error::Error>,
    initialized: bool,
    sessions: Vec<Arc<BrowserSession>>,
    reaper: Option<Reaper>,
}
// Created lazily on the first unclosed Browser. Never join owners from
// a Python finalizer. Shutdown drains the queue before platform teardown.
struct Reaper {
    sender: std::sync::mpsc::Sender<Arc<BrowserSession>>,
    worker: std::thread::JoinHandle<Vec<pyv8c_host_client::error::Error>>,
}
impl Reaper {
    fn start() -> std::io::Result<Self> {
        let (sender, rx) = std::sync::mpsc::channel::<Arc<BrowserSession>>();
        let worker = std::thread::Builder::new()
            .name("pyv8c-host-release".into())
            .spawn(move || {
                let mut errors = Vec::new();
                for session in rx {
                    if let Err(e) = session.host.close() {
                        errors.push(e);
                    }
                    // Dropping Py<T> while detached defers DECREF until a
                    // future PyO3 call, which an idle program may never make.
                    // Attach only after joining owners and guard finalizer reentry.
                    Python::attach(|py| {
                        crate::extensions::scoped(|| session.release_callbacks(py))
                    });
                }
                errors
            })?;
        Ok(Self { sender, worker })
    }
}
impl BrowserSession {
    pub fn unregister(self: &Arc<Self>, defer: bool) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let mut state = owner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(index) = state.sessions.iter().position(|s| Arc::ptr_eq(s, self)) else {
            return;
        };
        if defer {
            if state.reaper.is_none() {
                match Reaper::start() {
                    Ok(worker) => state.reaper = Some(worker),
                    Err(error) => {
                        eprintln!("Host cleanup deferred to interpreter shutdown: {error}");
                        return;
                    }
                }
            }
            if state
                .reaper
                .as_ref()
                .unwrap()
                .sender
                .send(self.clone())
                .is_err()
            {
                eprintln!("Host release worker exited; retaining session for shutdown");
                return;
            }
        }
        state.sessions.swap_remove(index);
    }
}
impl InterpreterState {
    pub fn new(directory: String) -> Self {
        Self {
            directory,
            dispatcher: OnceLock::new(),
            inner: Arc::new(Mutex::new(Inner {
                closed: false,
                close_complete: false,
                close_errors: Vec::new(),
                initialized: false,
                sessions: vec![],
                reaper: None,
            })),
            close_done: std::sync::Condvar::new(),
        }
    }
    pub fn dispatcher(
        &self,
    ) -> pyv8c_host_client::error::Result<Arc<crate::async_bridge::Dispatcher>> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.closed {
            return Err(pyv8c_host_client::error::Error {
                status: Status::Closed as i32,
                message: "runtime closed".into(),
            });
        }
        if let Some(dispatcher) = self.dispatcher.get() {
            return Ok(dispatcher.clone());
        }
        let dispatcher = crate::async_bridge::Dispatcher::new()?;
        if self.dispatcher.set(dispatcher.clone()).is_err() {
            dispatcher.close()?;
        }
        Ok(self.dispatcher.get().unwrap().clone())
    }
    pub fn create(
        &self,
        idl_path: Option<PathBuf>,
        environment: Option<String>,
    ) -> pyv8c_host_client::error::Result<Arc<BrowserSession>> {
        // No interpreter-wide lock during file I/O or linking. Recheck shutdown before V8 entry.
        let root = Path::new(&self.directory);
        let config = pyv8c_host_client::BrowserConfig::from_input(
            &idl_path.unwrap_or_else(|| root.join("idl/idl.zip")),
            &root.join("envs/default.json"),
            environment.as_deref(),
        )?;
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.closed {
            return Err(pyv8c_host_client::error::Error {
                status: Status::Closed as i32,
                message: "runtime 已关闭".into(),
            });
        }
        initialize(&self.directory)?;
        inner.initialized = true;
        let session = Arc::new(BrowserSession {
            host: Host::create(config)?,
            owner: Arc::downgrade(&self.inner),
            callbacks: Mutex::new(Some(SessionCallbacks::default())),
        });
        inner.sessions.push(session.clone());
        Ok(session)
    }
}
#[pyfunction]
pub fn close_runtime(py: Python<'_>, state: &InterpreterState) -> PyResult<()> {
    guard()?;
    let state_address = state as *const InterpreterState as usize;
    let already_closing = {
        let mut inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.closed {
            true
        } else {
            inner.closed = true;
            false
        }
    };
    if already_closing {
        let errors = py.detach(|| {
            let state = unsafe { &*(state_address as *const InterpreterState) };
            let mut inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
            while !inner.close_complete {
                inner = state
                    .close_done
                    .wait(inner)
                    .unwrap_or_else(|e| e.into_inner());
            }
            inner.close_errors.clone()
        });
        return report_close_errors(py, errors);
    }
    let (sessions, initialized, reaper) = {
        let mut inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        (
            std::mem::take(&mut inner.sessions),
            inner.initialized,
            inner.reaper.take(),
        )
    };
    let errors = py.detach(|| {
        let mut errors = vec![];
        for session in &sessions {
            if let Err(e) = session.host.close() {
                errors.push(e);
            }
        }
        if let Some(reaper) = reaper {
            drop(reaper.sender);
            match reaper.worker.join() {
                Ok(failures) => errors.extend(failures),
                Err(_) => errors.push(pyv8c_host_client::error::Error {
                    status: Status::Panic as i32,
                    message: "host release worker panicked".into(),
                }),
            }
        }
        if let Some(dispatcher) = state.dispatcher.get()
            && let Err(error) = dispatcher.close()
        {
            errors.push(error);
        }
        if let Err(e) = crate::network::shutdown() {
            errors.push(e);
        }
        if initialized && let Err(e) = shutdown() {
            errors.push(e);
        }
        errors
    });
    for session in sessions {
        session.release_callbacks(py);
    }
    {
        let mut inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.close_errors = errors.clone();
        inner.close_complete = true;
        state.close_done.notify_all();
    }
    report_close_errors(py, errors)
}
fn report_close_errors(
    py: Python<'_>,
    errors: Vec<pyv8c_host_client::error::Error>,
) -> PyResult<()> {
    if errors.is_empty() {
        return Ok(());
    }
    let exceptions = errors
        .into_iter()
        .map(|e| convert(e).into_value(py))
        .collect::<Vec<_>>();
    let group = py
        .import("builtins")?
        .getattr("ExceptionGroup")?
        .call1(("原生运行时关闭失败", exceptions))?;
    Err(PyErr::from_value(group))
}

#[pyfunction]
pub fn pending_async(state: &InterpreterState) -> usize {
    state.dispatcher.get().map_or(0, |d| d.count())
}
