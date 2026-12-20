use crate::errors::{budget, convert, guard};
use pyo3::prelude::*;
use pyv8c_host_client::{Operation, protocol::Status};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
#[pyclass(module = "pyv8c._pyv8c")]
pub struct OperationHandle {
    pub operation: Arc<Operation>,
    pub output: crate::network::Output,
}
#[pymethods]
impl OperationHandle {
    fn wait(slf: Py<Self>, py: Python<'_>) -> PyResult<Py<PyAny>> {
        guard()?;
        py.import("pyv8c.async_api")?
            .getattr("_wait_operation")?
            .call1((slf,))
            .map(Bound::unbind)
    }
    fn _subscribe(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        guard()?;
        let module = py.import("pyv8c._pyv8c")?;
        let state = module.getattr("_state")?;
        let state = state.extract::<PyRef<'_, crate::shutdown::InterpreterState>>()?;
        let dispatcher = state.dispatcher().map_err(convert)?;
        dispatcher.subscribe(py, self.operation.clone(), self.output.clone())
    }
    fn cancel(&self, py: Python<'_>) -> PyResult<()> {
        guard()?;
        py.detach(|| self.operation.cancel()).map_err(convert)
    }
    #[pyo3(signature=(timeout=None))]
    pub fn result(&self, py: Python<'_>, timeout: Option<f64>) -> PyResult<Py<PyAny>> {
        guard()?;
        let duration = budget(timeout)?;
        let deadline = (duration != 0).then(|| Instant::now() + Duration::from_nanos(duration));
        loop {
            // Bound signal checks without renewing the caller's total budget.
            let signal_check = Instant::now() + Duration::from_millis(20);
            let until = deadline.map_or(signal_check, |end| end.min(signal_check));
            let result = py.detach(|| self.operation.result_until(until));
            match result {
                Err(e) if e.status == Status::Pending as i32 => {
                    py.check_signals()?;
                    if deadline.is_some_and(|end| Instant::now() >= end) {
                        py.detach(|| self.operation.trace_wait_timeout());
                        return Err(pyo3::exceptions::PyTimeoutError::new_err(
                            "等待超时，操作仍在运行",
                        ));
                    }
                }
                value => return self.output.convert(py, value),
            }
        }
    }
}
