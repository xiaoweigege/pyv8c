use super::{Browser, Page};
use crate::errors::{convert, guard};
use pyo3::prelude::*;
use std::sync::Arc;
#[pyclass(module = "pyv8c._pyv8c", weakref)]
pub struct Profile {
    pub(super) browser: std::sync::Mutex<Option<Py<Browser>>>,
    pub id: u64,
    pub(super) callbacks: std::sync::Mutex<Vec<Py<PyAny>>>,
}
#[pymethods]
impl Profile {
    #[getter]
    pub(crate) fn browser(&self, py: Python<'_>) -> PyResult<Py<Browser>> {
        use pyo3::sync::MutexExt;
        self.browser
            .lock_py_attached(py)
            .map_err(|_| {
                pyo3::exceptions::PyRuntimeError::new_err("profile browser lock poisoned")
            })?
            .as_ref()
            .map(|browser| browser.clone_ref(py))
            .ok_or_else(|| {
                pyo3::exceptions::PyRuntimeError::new_err("profile browser has been collected")
            })
    }
    fn __traverse__(&self, visit: pyo3::PyVisit<'_>) -> Result<(), pyo3::PyTraverseError> {
        if let Ok(browser) = self.browser.try_lock()
            && let Some(browser) = browser.as_ref()
        {
            visit.call(browser)?;
        }
        if let Ok(callbacks) = self.callbacks.try_lock() {
            for callback in callbacks.iter() {
                visit.call(callback)?;
            }
        }
        Ok(())
    }
    fn __clear__(&self) {
        if let Ok(mut browser) = self.browser.try_lock() {
            browser.take();
        }
        if let Ok(mut callbacks) = self.callbacks.try_lock() {
            callbacks.clear();
        }
    }
    pub(crate) fn release_callbacks(&self, py: Python<'_>) {
        use pyo3::sync::MutexExt;
        if let Ok(mut callbacks) = self.callbacks.lock_py_attached(py) {
            callbacks.clear();
        }
    }
    #[getter]
    fn environment(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let session = self.browser(py)?.borrow(py).session.clone();
        let environment = session.profile_environment(self.id).map_err(convert)?;
        py.import("json")?
            .call_method1("loads", (environment.json(),))
            .map(Bound::unbind)
    }
    #[getter]
    fn web_api_overrides(slf: Py<Self>, py: Python<'_>) -> PyResult<Py<PyAny>> {
        py.import("pyv8c.web_api_overrides")?
            .getattr("WebAPIOverrides")?
            .call1((slf,))
            .map(Bound::unbind)
    }
    #[pyo3(signature=(action,payload,callback=None))]
    fn _web_api_overrides(
        &self,
        py: Python<'_>,
        action: String,
        payload: String,
        callback: Option<Py<PyAny>>,
    ) -> PyResult<String> {
        guard()?;
        let session = self.browser(py)?.borrow(py).session.clone();
        let profile = self.id;
        if action == "diagnostics" || action == "reset" {
            return py
                .detach(|| session.host.profile_diagnostics(profile, action == "reset"))
                .map_err(convert);
        }
        if action == "configure" {
            session
                .configure_members(profile, &payload)
                .map_err(convert)?;
            return Ok(String::new());
        }
        let callback = callback
            .ok_or_else(|| pyo3::exceptions::PyTypeError::new_err("callback must be callable"))?;
        if !callback.bind(py).is_callable() {
            return Err(pyo3::exceptions::PyTypeError::new_err(
                "callback must be callable",
            ));
        }
        let name = payload;
        let root = crate::extensions::root_callback(py, callback.clone_ref(py))?;
        let route = Arc::new(crate::extensions::Extension::new(
            py,
            root.clone_ref(py).into_any(),
        )?);
        session
            .register_member(profile, &action, &name, route)
            .map_err(convert)?;
        use pyo3::sync::MutexExt;
        self.callbacks
            .lock_py_attached(py)
            .map_err(|_| {
                pyo3::exceptions::PyRuntimeError::new_err("profile callback lock poisoned")
            })?
            .push(root.into_any());
        Ok(String::new())
    }
    pub(super) fn new_page(slf: Py<Self>, py: Python<'_>) -> PyResult<Page> {
        guard()?;
        let profile = slf.borrow(py);
        let id = profile.id;
        let session = profile.browser(py)?.borrow(py).session.clone();
        drop(profile);
        let entries = session.page_entries(id).map_err(convert)?;
        // SAFETY: dispatch consumes Extension pointers. The session owns the
        // callbacks through close, and entries covers concurrent page creation.
        let group = py
            .detach(|| unsafe { session.host.page(id, &entries, crate::extensions::dispatch) })
            .map_err(convert)?;
        Ok(Page {
            profile: slf,
            group,
        })
    }
    fn close(&self, py: Python<'_>) -> PyResult<()> {
        guard()?;
        let s = self.browser(py)?.borrow(py).session.clone();
        let result = py.detach(|| s.host.close_profile(self.id));
        use pyo3::sync::MutexExt;
        let browser_object = self.browser(py)?;
        let browser = browser_object.borrow(py);
        let mut slot = browser.default_profile.lock_py_attached(py).unwrap();
        if slot.as_ref().is_some_and(|p| p.borrow(py).id == self.id) {
            slot.take();
        }
        drop(slot);
        s.release_profile(self.id);
        self.callbacks
            .lock_py_attached(py)
            .map_err(|_| {
                pyo3::exceptions::PyRuntimeError::new_err("profile callback lock poisoned")
            })?
            .clear();
        result.map_err(convert)
    }
}
