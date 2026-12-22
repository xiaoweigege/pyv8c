//! Adapter for explicitly registered Python transports. No Python objects cross
//! into the request data or V8; Rust owns both snapshots and cancellation.
use crate::{CallbackId, NativeError};
use pyo3::prelude::*;
use pyv8c_core::{Hook, HttpError, Request, Response, Session};
use std::{cell::Cell, sync::Arc};

pub type Input = (String, String, Vec<(String, String)>, Vec<u8>);
pub type Output = (u16, Vec<u8>, Vec<(String, Vec<u8>)>, String);

thread_local! { static INVOKING: Cell<bool> = const{Cell::new(false)}; }
pub fn in_hook() -> bool {
    INVOKING.get()
}

fn hook(callback: Py<PyAny>) -> PyResult<Hook> {
    let id = CallbackId::register(callback)?;
    Ok(Arc::new(move |request| {
        struct Guard;
        impl Drop for Guard {
            fn drop(&mut self) {
                INVOKING.set(false);
            }
        }
        INVOKING.set(true);
        let _guard = Guard;
        id.invoke(|callback| {
            let args = (
                &request.url,
                &request.method,
                &request.headers,
                request.body.as_slice(),
            );
            let result: Option<Output> = callback.call1(args)?.extract()?;
            Ok(result.map(|(status, body, headers, url)| Response {
                status,
                body,
                headers,
                url,
            }))
        })
        .map_err(HttpError::msg)
    }))
}

#[pyclass(frozen)]
pub struct Network {
    transport: Session,
    pub profile: Arc<crate::host::ProfileState>,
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
        let interceptor = interceptor.map(hook).transpose()?;
        let loader = loader.map(hook).transpose()?;
        let transport = py
            .detach(move || Session::with_hooks(env, interceptor, loader))
            .map_err(|e| NativeError::new_err(e.to_string()))?;
        let profile = crate::host::ProfileState::new().map_err(NativeError::new_err)?;
        Ok(Self { transport, profile })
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
