mod callbacks;
#[cfg(feature = "navigation")]
mod navigation;
mod operation;
use callbacks::CallbackId;
use operation::{Kind, Pending};

use pyo3::{
    exceptions::{PyImportError, PyRuntimeError, PyTimeoutError, PyValueError},
    prelude::*,
};
use pyv8c_host_client::{self as host, Error, Idl, Override, Owner};
use std::{
    ffi::CString,
    sync::Arc,
    time::{Duration, Instant},
};

pyo3::create_exception!(_pyv8c, NativeError, PyRuntimeError);

#[pyfunction]
fn initialize(py: Python<'_>, directory: String) -> PyResult<()> {
    let path = CString::new(directory)?;
    py.detach(move || host::initialize(path))
        .map_err(PyImportError::new_err)
}
#[pyfunction]
fn shutdown(py: Python<'_>) -> PyResult<()> {
    guard()?;
    py.detach(host::shutdown).map_err(NativeError::new_err)
}

#[pyfunction]
fn guard() -> PyResult<()> {
    #[cfg(feature = "navigation")]
    let inside_hook = navigation::in_hook();
    #[cfg(not(feature = "navigation"))]
    let inside_hook = false;
    if host::in_callback() || inside_hook {
        return Err(NativeError::new_err(
            "Cannot synchronously reenter the host from a Python extension",
        ));
    }
    Ok(())
}

type Input = (String, String, String, Option<String>, Option<Py<PyAny>>);
fn process_override((interface, member, kind, fixed, callback): Input) -> PyResult<Override> {
    match (fixed, callback) {
        (Some(json), None) => Ok(Override::fixed(interface, member, kind, json)?),
        (None, Some(callback)) => {
            let id = CallbackId::register(callback)?;
            Ok(Override::callback(interface, member, kind, move |args| {
                id.invoke(|callback| callback.call1((args,))?.extract())
            })?)
        }
        _ => Err(NativeError::new_err(
            "Expected either a value or a callback",
        )),
    }
}

#[pyclass(frozen)]
struct FrozenIdl(Idl);

#[pymethods]
impl FrozenIdl {
    #[new]
    fn new(bytes: &[u8]) -> PyResult<Self> {
        Idl::load(Arc::from(bytes))
            .map(Self)
            .map_err(NativeError::new_err)
    }
    #[getter]
    fn version(&self) -> &str {
        self.0.version()
    }
    fn validate(
        &self,
        interface: String,
        member: String,
        kind: String,
        fixed: Option<String>,
    ) -> PyResult<()> {
        self.0
            .validate(&interface, &member, &kind, fixed.as_deref())
            .map_err(NativeError::new_err)
    }
}

fn merge_overrides(
    idl: &Idl,
    current: &str,
    entries: &[Input],
) -> PyResult<pyv8c_web::environment::Environment> {
    let environment: serde_json::Value =
        serde_json::from_str(current).map_err(|error| NativeError::new_err(error.to_string()))?;
    let mut patch = serde_json::json!({});
    let mut seen = std::collections::HashSet::new();
    for (interface, member, kind, fixed, callback) in entries {
        if !seen.insert((interface, member, kind)) {
            return Err(NativeError::new_err(format!(
                "duplicate override: {interface}.{member} ({kind})"
            )));
        }
        if fixed.is_some() == callback.is_some() {
            return Err(NativeError::new_err("expected either a value or callback"));
        }
        idl.validate(interface, member, kind, fixed.as_deref())
            .map_err(NativeError::new_err)?;
        if let Some((group, field)) = pyv8c_web::environment::Environment::path(interface, member) {
            if kind != "getter" || callback.is_some() {
                return Err(NativeError::new_err(format!(
                    "environment override must be a fixed getter: {interface}.{member}"
                )));
            }
            let value = serde_json::from_str::<serde_json::Value>(fixed.as_deref().unwrap())
                .map_err(|error| NativeError::new_err(error.to_string()))?;
            patch[group][field] = value;
        }
    }
    pyv8c_web::environment::Environment::new(
        idl.version(),
        Some(
            &serde_json::Value::Object(environment.as_object().cloned().unwrap_or_default())
                .to_string(),
        ),
        Some(&patch.to_string()),
    )
    .map_err(|error| NativeError::new_err(error.to_string()))
}

#[pyclass(frozen)]
struct NativePage(Option<Owner>);

impl NativePage {
    fn owner(&self) -> &Owner {
        self.0.as_ref().expect("live page")
    }
}

impl Drop for NativePage {
    fn drop(&mut self) {
        // GC can release the last page while an interrupted JS callback is
        // returning to Python. Never wait for its owner holding the GIL.
        let owner = self.0.take();
        Python::try_attach(move |py| py.detach(move || drop(owner)));
    }
}

#[pyclass(frozen)]
struct Environment(pyv8c_web::environment::Environment);

#[pymethods]
impl Environment {
    #[new]
    #[pyo3(signature=(version,browser=None,profile=None))]
    fn new(version: &str, browser: Option<&str>, profile: Option<&str>) -> PyResult<Self> {
        pyv8c_web::environment::Environment::new(version, browser, profile)
            .map(Self)
            .map_err(|e| NativeError::new_err(e.to_string()))
    }
    #[getter]
    fn json(&self) -> String {
        self.0.json()
    }
    fn with_overrides(&self, idl: &FrozenIdl, entries: Vec<Input>) -> PyResult<Self> {
        merge_overrides(&idl.0, &self.0.json(), &entries).map(Self)
    }
}

fn deadline(seconds: f64) -> PyResult<Instant> {
    Duration::try_from_secs_f64(seconds)
        .ok()
        .filter(|d| !d.is_zero())
        .and_then(|d| Instant::now().checked_add(d))
        .ok_or_else(|| PyValueError::new_err("timeout must be finite and positive"))
}
fn operation_error(error: Error) -> PyErr {
    match error {
        Error::Timeout => {
            PyTimeoutError::new_err("Page operation exceeded its deadline (status=14)")
        }
        Error::Closed => {
            let error = NativeError::new_err("Page closed or operation cancelled");
            Python::attach(|py| error.value(py).setattr("status", 4))
                .err()
                .unwrap_or(error)
        }
        Error::StaleDocument => {
            let error = NativeError::new_err("Document operation was superseded (status=11)");
            Python::attach(|py| error.value(py).setattr("status", 11))
                .err()
                .unwrap_or(error)
        }
        Error::Failed(message) => NativeError::new_err(message),
    }
}
#[pymethods]
impl NativePage {
    #[new]
    #[pyo3(signature=(idl,environment,entries,network,trace=None))]
    fn new(
        py: Python<'_>,
        idl: &FrozenIdl,
        environment: String,
        entries: Vec<Input>,
        network: Option<&Bound<'_, PyAny>>,
        trace: Option<String>,
    ) -> PyResult<Self> {
        guard()?;
        let environment = merge_overrides(&idl.0, &environment, &entries)?;
        let environment = Some(CString::new(environment.json())?);
        let overrides = entries
            .into_iter()
            .map(process_override)
            .collect::<PyResult<Vec<_>>>()?;
        let bytes = idl.0.bytes();
        #[cfg(feature = "navigation")]
        let network = network
            .ok_or_else(|| NativeError::new_err("Profile network is required"))?
            .extract::<PyRef<'_, navigation::Network>>()?;
        #[cfg(feature = "navigation")]
        let (network, profile_state) = (Some(network.session()), Some(network.profile.clone()));
        #[cfg(not(feature = "navigation"))]
        let profile_state = None;
        #[cfg(not(feature = "navigation"))]
        let network = match network {
            None => None,
            Some(_) => return Err(NativeError::new_err("Network support was not built")),
        };
        py.detach(move || {
            Owner::start(bytes, environment, overrides, trace, network, profile_state)
        })
        .map(|owner| Self(Some(owner)))
        .map_err(NativeError::new_err)
    }
    #[pyo3(signature=(source, timeout=Some(30.0), filename=None))]
    fn evaluate(
        &self,
        py: Python<'_>,
        source: String,
        timeout: Option<f64>,
        filename: Option<String>,
    ) -> PyResult<String> {
        guard()?;
        if source.contains('\0') {
            return Err(PyValueError::new_err("source contains NUL"));
        }
        let deadline = timeout.map(deadline).transpose()?;
        py.detach(|| self.owner().evaluate(source, deadline, filename))
            .map_err(operation_error)
    }
    #[pyo3(signature=(source, timeout, filename=None))]
    fn submit(
        &self,
        py: Python<'_>,
        source: String,
        timeout: Option<f64>,
        filename: Option<String>,
    ) -> PyResult<Pending> {
        guard()?;
        if source.contains('\0') {
            return Err(PyValueError::new_err("source contains NUL"));
        }
        let end = timeout.map(deadline).transpose()?;
        let op = py
            .detach(|| self.owner().submit(source, end, filename))
            .map_err(operation_error)?;
        Ok(Pending(Kind::Script(op)))
    }
    #[cfg(feature = "navigation")]
    fn replace_document(&self, py: Python<'_>) -> PyResult<u64> {
        guard()?;
        py.detach(|| self.owner().replace_document())
            .map_err(operation_error)
    }
    #[cfg(feature = "navigation")]
    fn goto(&self, py: Python<'_>, url: String, timeout: f64) -> PyResult<String> {
        let end = deadline(timeout)?;
        guard()?;
        py.detach(|| self.owner().goto(&url, end))
            .map_err(operation_error)
    }
    fn diagnostics(&self, py: Python<'_>, reset: bool) -> PyResult<String> {
        guard()?;
        py.detach(|| self.owner().diagnostics(reset))
            .map_err(operation_error)
    }
    fn trace(&self, py: Python<'_>, command: String) -> PyResult<String> {
        guard()?;
        py.detach(|| self.owner().trace(command))
            .map_err(operation_error)
    }
    fn submit_trace(&self, py: Python<'_>, command: String) -> PyResult<Pending> {
        guard()?;
        let op = py
            .detach(|| self.owner().submit_trace(command))
            .map_err(operation_error)?;
        Ok(Pending(Kind::Script(op)))
    }
    fn take_final_trace(&self, py: Python<'_>) -> PyResult<String> {
        guard()?;
        py.detach(|| self.owner().take_final_trace())
            .map_err(NativeError::new_err)
    }
    #[cfg(feature = "navigation")]
    fn submit_navigation(&self, py: Python<'_>, url: String, timeout: f64) -> PyResult<Pending> {
        guard()?;
        let end = deadline(timeout)?;
        let op = py
            .detach(|| self.owner().submit_navigation(url, end))
            .map_err(operation_error)?;
        Ok(Pending(Kind::Script(op)))
    }
    fn request_close(&self) -> PyResult<()> {
        guard()?;
        self.owner().request_close();
        Ok(())
    }
    #[cfg(feature = "navigation")]
    fn request(
        &self,
        py: Python<'_>,
        request: navigation::Input,
        timeout: f64,
    ) -> PyResult<navigation::Output> {
        guard()?;
        let end = deadline(timeout)?;
        let request = navigation::input(request);
        py.detach(|| self.owner().request(request, end))
            .map(navigation::output)
            .map_err(operation_error)
    }
    #[cfg(feature = "navigation")]
    fn submit_request(
        &self,
        py: Python<'_>,
        request: navigation::Input,
        timeout: f64,
    ) -> PyResult<Pending> {
        guard()?;
        let end = deadline(timeout)?;
        let request = navigation::input(request);
        let op = py
            .detach(|| self.owner().submit_request(request, end))
            .map_err(operation_error)?;
        Ok(Pending(Kind::Request(op)))
    }
    fn close(&self, py: Python<'_>) -> PyResult<()> {
        guard()?;
        py.detach(|| self.owner().close())
            .map_err(NativeError::new_err)
    }
}

#[pymodule(gil_used = false)]
fn _pyv8c(module: &Bound<'_, PyModule>) -> PyResult<()> {
    if unsafe { pyo3::ffi::PyInterpreterState_GetID(pyo3::ffi::PyInterpreterState_Get()) } != 0 {
        return Err(PyImportError::new_err("subinterpreters are not supported"));
    }
    module.add_class::<NativePage>()?;
    module.add_class::<Pending>()?;
    module.add_class::<FrozenIdl>()?;
    module.add_class::<Environment>()?;
    module.add_function(wrap_pyfunction!(guard, module)?)?;
    #[cfg(feature = "navigation")]
    module.add_class::<navigation::Network>()?;
    let error = module.py().get_type::<NativeError>();
    error.setattr("status", 15)?;
    module.add("NativeError", error)?;
    module.add_function(wrap_pyfunction!(initialize, module)?)?;
    module.add_function(wrap_pyfunction!(shutdown, module)?)?;
    Ok(())
}
