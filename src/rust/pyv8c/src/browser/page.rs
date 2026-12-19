use super::Profile;
use crate::{
    errors::{budget, convert, guard},
    operation::OperationHandle,
    shutdown::BrowserSession,
};
use pyo3::prelude::*;
use std::sync::Arc;
#[pyclass(module = "pyv8c._pyv8c")]
pub struct Page {
    #[pyo3(get)]
    pub profile: Py<Profile>,
    pub group: Arc<pyv8c_host_client::ExecutionGroup>,
}
impl Page {
    pub fn session(&self, py: Python<'_>) -> Arc<BrowserSession> {
        self.profile
            .borrow(py)
            .browser(py)
            .expect("Page keeps its Profile and Browser alive")
            .borrow(py)
            .session
            .clone()
    }
}
#[pymethods]
impl Page {
    #[pyo3(signature=(source,timeout=Some(30.0)))]
    fn submit(
        &self,
        py: Python<'_>,
        source: String,
        timeout: Option<f64>,
    ) -> PyResult<OperationHandle> {
        guard()?;
        let budget = budget(timeout)?;
        if source.contains('\0') {
            return Err(pyo3::exceptions::PyValueError::new_err("source 包含 NUL"));
        }
        let operation = py
            .detach(|| self.group.submit(&source, budget))
            .map_err(convert)?;
        Ok(OperationHandle {
            operation,
            output: crate::network::Output::Text,
        })
    }
    #[pyo3(signature=(source,timeout=Some(30.0)))]
    fn evaluate(
        &self,
        py: Python<'_>,
        source: String,
        timeout: Option<f64>,
    ) -> PyResult<Py<PyAny>> {
        self.submit(py, source, timeout)?.result(py, None)
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "Expose named HTTP options as Python keyword-only arguments"
    )]
    #[pyo3(signature=(url,*,method="GET",headers=None,body=None,cors_origin=None,credentials="include",timeout=Some(30.0)))]
    fn request(
        &self,
        py: Python<'_>,
        url: String,
        method: &str,
        headers: Option<pyv8c_host_client::network::Headers>,
        body: Option<&[u8]>,
        cors_origin: Option<&str>,
        credentials: &str,
        timeout: Option<f64>,
    ) -> PyResult<Py<PyAny>> {
        self.submit_request(
            py,
            url,
            method,
            headers,
            body,
            cors_origin,
            credentials,
            timeout,
        )?
        .result(py, None)
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "Expose named HTTP options as Python keyword-only arguments"
    )]
    #[pyo3(signature=(url,*,method="GET",headers=None,body=None,cors_origin=None,credentials="include",timeout=Some(30.0)))]
    fn submit_request(
        &self,
        py: Python<'_>,
        url: String,
        method: &str,
        headers: Option<pyv8c_host_client::network::Headers>,
        body: Option<&[u8]>,
        cors_origin: Option<&str>,
        credentials: &str,
        timeout: Option<f64>,
    ) -> PyResult<OperationHandle> {
        guard()?;
        let timeout = budget(timeout)?;
        let session = self.session(py);
        let callbacks = session.hooks(self.profile.borrow(py).id);
        use pyv8c_host_client::network::{Credentials, Policy};
        let policy = Policy {
            cors_origin,
            credentials: match credentials {
                "include" => Credentials::Include,
                "same-origin" => Credentials::SameOrigin,
                "omit" => Credentials::Omit,
                _ => {
                    return Err(pyo3::exceptions::PyValueError::new_err(
                        "credentials must be include, same-origin or omit",
                    ));
                }
            },
        };
        let output = crate::network::Output::http(callbacks)?;
        let hook = output.hook();
        let request = pyv8c_host_client::network::Request {
            url,
            method: method.to_owned(),
            headers: headers.unwrap_or_default(),
            body: body.unwrap_or_default(),
        };
        let operation = py
            .detach(|| unsafe { self.group.request(request, policy, timeout, hook) })
            .map_err(convert)?;
        Ok(OperationHandle { operation, output })
    }
    #[pyo3(signature=(url, timeout=30.0))]
    fn goto(&self, py: Python<'_>, url: String, timeout: f64) -> PyResult<Py<PyAny>> {
        self._navigate(py, url, timeout)?.result(py, None)
    }
    fn _navigate(&self, py: Python<'_>, url: String, timeout: f64) -> PyResult<OperationHandle> {
        guard()?;
        let timeout = budget(Some(timeout))?;
        let operation = py
            .detach(|| self.group.navigate(&url, timeout))
            .map_err(convert)?;
        Ok(OperationHandle {
            operation,
            output: crate::network::Output::Text,
        })
    }
    fn replace_document(&self, py: Python<'_>) -> PyResult<u64> {
        guard()?;
        py.detach(|| self.group.replace()).map_err(convert)
    }
    fn close(&self, py: Python<'_>) -> PyResult<()> {
        guard()?;
        let s = self.session(py);
        py.detach(|| s.host.close_page(&self.group))
            .map_err(convert)
    }
}
