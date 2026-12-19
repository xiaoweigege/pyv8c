use pyo3::{
    prelude::*,
    types::{PyDict, PyTuple},
};
use pyv8c_host_client::{ExtensionResult, protocol::Status};
use std::{
    cell::Cell,
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
};
thread_local! {static ACTIVE:Cell<bool>=const{Cell::new(false)};}
pub fn in_extension() -> bool {
    ACTIVE.with(Cell::get)
}
pub fn scoped<T>(f: impl FnOnce() -> T) -> T {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            ACTIVE.with(|a| a.set(self.0));
        }
    }
    let _reset = Reset(ACTIVE.with(|a| a.replace(true)));
    f()
}
#[pyclass(module = "pyv8c._pyv8c", weakref)]
pub struct CallbackRoot {
    callback: std::sync::Mutex<Option<Py<PyAny>>>,
}
impl CallbackRoot {
    pub(crate) fn invoke(&self, py: Python<'_>, args: &Bound<'_, PyTuple>) -> PyResult<Py<PyAny>> {
        use pyo3::sync::MutexExt;
        let callback = self
            .callback
            .lock_py_attached(py)
            .map_err(|_| pyo3::exceptions::PyRuntimeError::new_err("callback root lock poisoned"))?
            .as_ref()
            .map(|c| c.clone_ref(py))
            .ok_or_else(|| pyo3::exceptions::PyReferenceError::new_err("callback was released"))?;
        callback.call(py, args, None)
    }
}
#[pymethods]
impl CallbackRoot {
    fn __traverse__(&self, visit: pyo3::PyVisit<'_>) -> Result<(), pyo3::PyTraverseError> {
        if let Ok(callback) = self.callback.try_lock()
            && let Some(callback) = callback.as_ref()
        {
            visit.call(callback)?;
        }
        Ok(())
    }
    fn __clear__(&self) {
        if let Ok(mut callback) = self.callback.try_lock() {
            callback.take();
        }
    }
}
pub fn root_callback(py: Python<'_>, callback: Py<PyAny>) -> PyResult<Py<CallbackRoot>> {
    Py::new(
        py,
        CallbackRoot {
            callback: std::sync::Mutex::new(Some(callback)),
        },
    )
}
pub struct Extension {
    callback: Py<PyAny>,
}
impl Extension {
    pub(crate) fn new(py: Python<'_>, root: Py<PyAny>) -> PyResult<Self> {
        let weak = py.import("weakref")?.call_method1("ref", (root,))?.unbind();
        Ok(Self { callback: weak })
    }
    pub(crate) fn invoke(&self, py: Python<'_>, args: Bound<'_, PyTuple>) -> PyResult<Py<PyAny>> {
        let root = self.callback.call0(py)?;
        if root.is_none(py) {
            return Err(pyo3::exceptions::PyReferenceError::new_err(
                "extension callback was released",
            ));
        }
        let root = root.bind(py).extract::<PyRef<'_, CallbackRoot>>()?;
        root.invoke(py, &args)
    }
}
unsafe extern "C" fn release(data: *const u8, size: usize) {
    // Only this allocator releases the boxed slice passed to Host.
    unsafe {
        drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(
            data.cast_mut(),
            size,
        )))
    }
}
pub(crate) unsafe extern "C" fn dispatch(
    data: *mut c_void,
    args: *const u8,
    count: usize,
    output: *mut ExtensionResult,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let extension = unsafe { &*(data as *const Extension) };
        scoped(|| {
            Python::attach(|py| {
                let result = (|| -> PyResult<Vec<u8>> {
                    let text =
                        std::str::from_utf8(unsafe { std::slice::from_raw_parts(args, count) })
                            .map_err(|_| {
                                pyo3::exceptions::PyValueError::new_err("invalid UTF-8")
                            })?;
                    let json = py.import("json")?;
                    let values = json.call_method1("loads", (text,))?;
                    let tuple =
                        PyTuple::new(py, values.try_iter()?.collect::<PyResult<Vec<_>>>()?)?;
                    let result = extension.invoke(py, tuple)?;
                    let kwargs = PyDict::new(py);
                    kwargs.set_item("ensure_ascii", false)?;
                    kwargs.set_item("allow_nan", false)?;
                    Ok(json
                        .call_method("dumps", (result,), Some(&kwargs))?
                        .extract::<String>()?
                        .into_bytes())
                })();
                let (status, bytes) = match result {
                    Ok(bytes) => (0, bytes),
                    Err(error) => {
                        let traceback = py
                            .import("traceback")
                            .and_then(|m| m.call_method1("format_exception", (error.value(py),)))
                            .and_then(|v| v.extract::<Vec<String>>())
                            .map(|v| v.concat())
                            .unwrap_or_else(|_| error.to_string());
                        (
                            Status::ProviderFailure as i32,
                            format!("PythonExtensionError: {traceback}").into_bytes(),
                        )
                    }
                };
                if bytes.len() > 1024 * 1024 {
                    return Status::Overflow as i32;
                }
                let size = bytes.len();
                let data = Box::into_raw(bytes.into_boxed_slice()).cast::<u8>();
                unsafe {
                    output.write(ExtensionResult {
                        data,
                        size,
                        release,
                    })
                };
                status
            })
        })
    }))
    .unwrap_or(Status::Panic as i32)
}
