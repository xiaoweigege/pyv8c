//! Adapter for explicitly registered Python transports. No Python objects cross
//! into the request data or V8; Rust owns both snapshots and cancellation.
use crate::{CallbackId, NativeError};
use pyo3::prelude::*;
use pyv8c_core::{Hook, HttpError, Request, Response, Session, TransportConfig};
use std::{cell::Cell, sync::Arc};

pub type Input = (String, String, Vec<(String, String)>, Vec<u8>);
type Output = (u16, Vec<u8>, Vec<(String, Vec<u8>)>, String);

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
pub struct Transport(TransportConfig);

#[pymethods]
impl Transport {
    fn capabilities(&self) -> PyResult<String> {
        self.0
            .capabilities()
            .map(|data| data.to_string())
            .map_err(|e| NativeError::new_err(e.to_string()))
    }

    #[new]
    #[pyo3(signature=(patch=None,base=None,profiles=None))]
    fn new(patch: Option<&str>, base: Option<&Self>, profiles: Option<&str>) -> PyResult<Self> {
        let config = match (base, profiles) {
            (Some(base), None) => base.0.clone(),
            (Some(_), Some(_)) => {
                return Err(NativeError::new_err(
                    "TLS profiles are fixed by the Browser and cannot be replaced on a Profile",
                ));
            }
            (None, Some(profiles)) => TransportConfig::with_profiles(profiles)
                .map_err(|e| NativeError::new_err(format!("invalid TLS profiles: {e:#}")))?,
            (None, None) => TransportConfig::default(),
        };
        match patch {
            None => Ok(Self(config)),
            Some(patch) => config
                .with_patch(patch)
                .map(Self)
                .map_err(|e| NativeError::new_err(format!("invalid transport: {e:#}"))),
        }
    }

    #[getter]
    fn json(&self) -> PyResult<String> {
        self.0
            .json()
            .map_err(|e| NativeError::new_err(e.to_string()))
    }
}

#[pyclass(frozen)]
pub struct Network {
    transport: Session,
    pub profile: Arc<crate::host::ProfileState>,
}
#[pymethods]
impl Network {
    #[new]
    #[pyo3(signature=(env,config,interceptor=None,loader=None,logs=None))]
    fn new(
        py: Python<'_>,
        env: &crate::Environment,
        config: &Transport,
        interceptor: Option<Py<PyAny>>,
        loader: Option<Py<PyAny>>,
        logs: Option<&crate::logging::NativeLogs>,
    ) -> PyResult<Self> {
        let env = env.0.clone();
        let config = config.0.clone();
        let interceptor = interceptor.map(hook).transpose()?;
        let loader = loader.map(hook).transpose()?;
        let dispatch = logs
            .map(|logs| logs.context().dispatch())
            .unwrap_or_default();
        let transport = py
            .detach(move || {
                Session::with_log_dispatch(&dispatch, || {
                    Session::with_transport(env, config, interceptor, loader)
                })
            })
            .map_err(|e| NativeError::new_err(e.to_string()))?;
        let profile = crate::host::ProfileState::new(&transport).map_err(NativeError::new_err)?;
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
