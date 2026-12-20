use pyo3::{
    exceptions::{PyRuntimeError, PyTimeoutError, PyValueError},
    prelude::*,
};
use pyv8c_host_client::{error::Error, protocol::Status};
pyo3::create_exception!(_pyv8c, NativeError, PyRuntimeError);
pub fn convert(error: Error) -> PyErr {
    if error.status == Status::TimedOut as i32 {
        PyTimeoutError::new_err(error.message)
    } else {
        let exception = NativeError::new_err((error.status, error.message));
        Python::attach(|py| {
            if let Err(error) = exception.value(py).setattr("status", error.status) {
                error.write_unraisable(py, None);
            }
        });
        exception
    }
}
pub fn budget(timeout: Option<f64>) -> PyResult<u64> {
    match timeout {
        None => Ok(0),
        Some(t) if t.is_finite() && t > 0.0 && t * 1e9 < (u64::MAX as f64) => {
            Ok((t * 1e9).max(1.0) as u64)
        }
        _ => Err(PyValueError::new_err("timeout 必须为正有限秒数或 None")),
    }
}
pub fn guard() -> PyResult<()> {
    if crate::extensions::in_extension() {
        Err(PyRuntimeError::new_err(
            "Python extension 不能同步重入公开 API",
        ))
    } else {
        Ok(())
    }
}
