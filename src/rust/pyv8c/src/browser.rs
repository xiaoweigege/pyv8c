use crate::{
    errors::{convert, guard},
    shutdown::{BrowserSession, InterpreterState},
};
use pyo3::prelude::*;
use std::{path::PathBuf, sync::Arc};

fn environment_input(py: Python<'_>, value: Option<Bound<'_, PyAny>>) -> PyResult<Option<String>> {
    let Some(value) = value else { return Ok(None) };
    if value.is_instance_of::<pyo3::types::PyDict>() {
        return py
            .import("json")?
            .call_method1("dumps", (value,))?
            .extract()
            .map(Some);
    }
    let path = value.extract::<PathBuf>()?;
    py.detach(|| pyv8c_host_client::BrowserConfig::read_environment(&path))
        .map(Some)
        .map_err(|error| convert(pyv8c_host_client::error::Error::invalid_argument(error)))
}

mod page;
mod profile;
pub use page::Page;
pub use profile::Profile;
#[pyclass(module = "pyv8c._pyv8c")]
pub struct Browser {
    pub session: Arc<BrowserSession>,
    default_profile: std::sync::Mutex<Option<Py<Profile>>>,
}
impl Drop for Browser {
    fn drop(&mut self) {
        self.session.unregister(true);
    }
}
#[pymethods]
impl Browser {
    #[new]
    #[pyo3(signature=(*, idl_path=None, environment=None))]
    fn new(
        py: Python<'_>,
        idl_path: Option<PathBuf>,
        environment: Option<Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        guard()?;
        let environment = environment_input(py, environment)?;
        let module = py.import("pyv8c._pyv8c")?;
        let state = module.getattr("_state")?;
        let state = state.extract::<PyRef<'_, InterpreterState>>()?;
        let state_ref: &InterpreterState = &state;
        let session = py
            .detach(|| state_ref.create(idl_path, environment))
            .map_err(convert)?;
        Ok(Self {
            session,
            default_profile: Default::default(),
        })
    }
    #[getter]
    fn idl_version(&self) -> &str {
        self.session.host.idl_version()
    }
    #[getter]
    fn environment(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        py.import("json")?
            .call_method1("loads", (self.session.host.environment().json(),))
            .map(Bound::unbind)
    }
    #[pyo3(signature=(*,environment=None,loader=None,interceptor=None))]
    fn new_profile(
        slf: Py<Self>,
        py: Python<'_>,
        environment: Option<Bound<'_, PyAny>>,
        loader: Option<Py<PyAny>>,
        interceptor: Option<Py<PyAny>>,
    ) -> PyResult<Py<Profile>> {
        guard()?;
        let session = slf.borrow(py).session.clone();
        let rooted_callbacks: Vec<Py<PyAny>> = [interceptor, loader]
            .into_iter()
            .flatten()
            .map(|callback| {
                crate::extensions::root_callback(py, callback).map(|root| root.into_any())
            })
            .collect::<PyResult<_>>()?;
        let callbacks = crate::network::Callbacks::new(
            py,
            rooted_callbacks
                .iter()
                .map(|root| root.clone_ref(py))
                .collect(),
        )?;
        let patch = environment_input(py, environment)?;
        let (id, environment) = py
            .detach(|| session.host.profile(patch.as_deref()))
            .map_err(convert)?;
        let profile = Py::new(
            py,
            Profile {
                browser: std::sync::Mutex::new(Some(slf)),
                id,
                callbacks: std::sync::Mutex::new(rooted_callbacks),
            },
        )?;
        let weak = py
            .import("weakref")?
            .call_method1("ref", (&profile,))?
            .unbind();
        if !session.register(id, environment.clone(), callbacks, weak) {
            return Err(convert(pyv8c_host_client::error::Error {
                status: pyv8c_host_client::protocol::Status::Closed as i32,
                message: "browser closed".into(),
            }));
        }
        Ok(profile)
    }
    fn new_page(slf: Py<Self>, py: Python<'_>) -> PyResult<Page> {
        use pyo3::sync::MutexExt;
        guard()?;
        let browser = slf.borrow(py);
        let mut slot = browser.default_profile.lock_py_attached(py).unwrap();
        if slot.is_none() {
            let profile = Self::new_profile(slf.clone_ref(py), py, None, None, None)?;
            *slot = Some(profile);
        }
        let profile = slot.as_ref().unwrap().clone_ref(py);
        drop(slot);
        Profile::new_page(profile, py)
    }
    fn __traverse__(&self, visit: pyo3::PyVisit<'_>) -> Result<(), pyo3::PyTraverseError> {
        if let Ok(slot) = self.default_profile.try_lock()
            && let Some(profile) = slot.as_ref()
        {
            visit.call(profile)?;
        }
        Ok(())
    }
    fn __clear__(&self) {
        // GC must not wait for a creator that is detached from Python.
        if let Ok(mut slot) = self.default_profile.try_lock() {
            slot.take();
        }
    }
    fn close(&self, py: Python<'_>) -> PyResult<()> {
        guard()?;
        let result = py.detach(|| self.session.host.close());
        self.session.release_callbacks(py);
        // new_page may hold the slot while detached in profile creation.
        use pyo3::sync::MutexExt;
        let previous = self.default_profile.lock_py_attached(py).unwrap().take();
        drop(previous);
        self.session.unregister(false);
        result.map_err(convert)
    }
    fn __enter__(slf: Py<Self>) -> Py<Self> {
        slf
    }
    fn __exit__(
        &self,
        py: Python<'_>,
        _ty: Bound<'_, PyAny>,
        _value: Bound<'_, PyAny>,
        _tb: Bound<'_, PyAny>,
    ) -> PyResult<()> {
        self.close(py)
    }
}
