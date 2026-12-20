//! Adapter for explicitly registered Python transports. No Python objects cross
//! into the request data or V8; Rust owns both snapshots and cancellation.
use crate::NativeError;
use pyo3::prelude::*;
use pyv8c_core::{Hook, HttpError, Request, Response, Session};
use std::{cell::Cell, sync::Arc};

pub type Input = (String, String, Vec<(String, String)>, Vec<u8>);
pub type Output = (u16, Vec<u8>, Vec<(String, Vec<u8>)>, String);

thread_local! { static INVOKING: Cell<bool> = const{Cell::new(false)}; }
pub fn in_hook() -> bool {
    INVOKING.get()
}

fn hook(callback: Py<PyAny>) -> Hook {
    Arc::new(move |request| {
        struct Guard;
        impl Drop for Guard {
            fn drop(&mut self) {
                INVOKING.set(false);
            }
        }
        INVOKING.set(true);
        let _guard = Guard;
        Python::try_attach(|py| -> PyResult<Option<Response>> {
            let args = (
                &request.url,
                &request.method,
                &request.headers,
                request.body.as_slice(),
            );
            let result: Option<Output> = callback.call1(py, args)?.extract(py)?;
            Ok(result.map(|(status, body, headers, url)| Response {
                status,
                body,
                headers,
                url,
            }))
        })
        .ok_or_else(|| HttpError::msg("Python interpreter is closing"))?
        .map_err(|e| HttpError::msg(e.to_string()))
    })
}

#[pyclass(frozen)]
pub struct Network {
    transport: Session,
}
#[pymethods]
impl Network {
    #[new]
    #[pyo3(signature=(env,interceptor=None,loader=None))]
    fn new(
        py: Python<'_>,
        env: &crate::Environment,
        interceptor: Option<Py<PyAny>>,
        loader: Option<Py<PyAny>>,
    ) -> PyResult<Self> {
        let env = env.0.clone();
        let transport = py
            .detach(move || Session::with_hooks(env, interceptor.map(hook), loader.map(hook)))
            .map_err(|e| NativeError::new_err(e.to_string()))?;
        Ok(Self { transport })
    }
    fn close(&self, py: Python<'_>) {
        py.detach(|| self.transport.close());
    }
}
impl Network {
    pub fn session(&self) -> Session {
        self.transport.clone()
    }
}

pub fn input((url, method, headers, body): Input) -> Request {
    Request {
        url,
        method,
        headers,
        body,
    }
}
pub fn output(out: Response) -> Output {
    (out.status, out.body, out.headers, out.url)
}
