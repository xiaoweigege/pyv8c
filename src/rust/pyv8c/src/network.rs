//! Callback-free operations hold no registration and never initialize the pool.
mod pool;
pub use pool::shutdown;
use pyo3::{
    exceptions::{PyTypeError, PyValueError},
    prelude::*,
    types::{PyBytes, PyTuple},
};
use pyv8c_host_client::{
    error,
    network::{Request, Submit, Ticket},
    protocol::Status,
};
use std::sync::{Arc, OnceLock, Weak};
pub struct Callbacks(Vec<Py<PyAny>>);
impl Callbacks {
    pub fn new(py: Python<'_>, callbacks: Vec<Py<PyAny>>) -> PyResult<Option<Arc<Self>>> {
        let weak = callbacks
            .into_iter()
            .map(|callback| {
                py.import("weakref")?
                    .call_method1("ref", (callback,))
                    .map(Bound::unbind)
            })
            .collect::<PyResult<Vec<_>>>()?;
        Ok((!weak.is_empty()).then(|| Arc::new(Self(weak))))
    }
}

pub struct Registration {
    id: u64,
    callbacks: Weak<Callbacks>,
    error: OnceLock<PyErr>,
}
impl Drop for Registration {
    fn drop(&mut self) {
        pool::remove(self.id)
    }
}
#[derive(Clone)]
pub enum Output {
    Text,
    Http(Option<Arc<Registration>>),
}
impl Output {
    pub fn http(callbacks: Option<Weak<Callbacks>>) -> PyResult<Self> {
        Ok(Self::Http(callbacks.map(pool::register).transpose()?))
    }
    pub fn hook(&self) -> Option<(u64, Submit)> {
        match self {
            Self::Http(Some(r)) => Some((r.id, pool::submit)),
            _ => None,
        }
    }
    pub fn convert(
        &self,
        py: Python<'_>,
        result: error::Result<Arc<pyv8c_host_client::ReplyBytes>>,
    ) -> PyResult<Py<PyAny>> {
        if let Self::Http(Some(reg)) = self {
            pool::remove(reg.id);
        }
        let data = result.map_err(|e| {
            if e.status == Status::ProviderFailure as i32
                && let Self::Http(Some(reg)) = self
                && let Some(err) = reg.error.get()
            {
                return err.clone_ref(py);
            }
            crate::errors::convert(e)
        })?;
        match self {
            Self::Text => Ok(String::from_utf8_lossy(&data)
                .into_owned()
                .into_pyobject(py)?
                .into_any()
                .unbind()),
            Self::Http(_) => decode(py, &data),
        }
    }
}

type Response = (i32, Vec<(String, Vec<u8>)>, Vec<u8>);
impl Registration {
    fn invoke(&self, py: Python<'_>, r: Request, ticket: &Ticket) -> PyResult<Option<Response>> {
        let module = py.import("pyv8c.network")?;
        let input = module.getattr("Request")?.call1((
            r.url,
            r.method,
            PyTuple::new(py, r.headers)?,
            PyBytes::new(py, &r.body),
        ))?;
        let Some(callbacks) = self.callbacks.upgrade() else {
            return Err(pyo3::exceptions::PyRuntimeError::new_err("profile closed"));
        };
        for weak in &callbacks.0 {
            if !ticket.active() {
                break;
            }
            let root = weak.call0(py)?;
            if root.is_none(py) {
                return Err(pyo3::exceptions::PyReferenceError::new_err(
                    "network callback was released",
                ));
            }
            let root = root
                .bind(py)
                .extract::<PyRef<'_, crate::extensions::CallbackRoot>>()?;
            let args = PyTuple::new(py, [input.clone()])?;
            let value = root.invoke(py, &args)?.into_bound(py);
            // A loader may have blocked across cancellation or document replacement.
            // Even reading a Response attribute can run arbitrary Python code.
            if !ticket.active() {
                return Ok(None);
            }
            if value.is_none() {
                continue;
            }
            if !value.is_instance(&module.getattr("Response")?)? {
                return Err(PyTypeError::new_err("expected Response or None"));
            }
            let status = value.getattr("status")?.extract::<i32>()?;
            if !(200..=599).contains(&status) {
                return Err(PyValueError::new_err("invalid HTTP status"));
            }
            let body = value
                .getattr("body")?
                .cast_into::<PyBytes>()?
                .as_bytes()
                .to_vec();
            let mut headers = vec![];
            for field in value.getattr("headers")?.try_iter()? {
                let (key, data) = field?.extract::<(String, Bound<'_, PyBytes>)>()?;
                headers.push((key, data.as_bytes().to_vec()));
            }
            return Ok(Some((status, headers, body)));
        }
        Ok(None)
    }
}

fn decode(py: Python<'_>, data: &[u8]) -> PyResult<Py<PyAny>> {
    let response =
        pyv8c_host_client::network::decode_response(data).map_err(crate::errors::convert)?;
    let headers = response
        .headers
        .into_iter()
        .map(|(name, value)| (name, PyBytes::new(py, &value)))
        .collect::<Vec<_>>();
    Ok(py
        .import("pyv8c.network")?
        .getattr("Response")?
        .call1((
            response.status,
            PyBytes::new(py, &response.body),
            PyTuple::new(py, headers)?,
            response.url,
        ))?
        .unbind())
}
