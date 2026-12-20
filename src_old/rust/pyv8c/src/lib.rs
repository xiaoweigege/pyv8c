mod async_bridge;
mod browser;
mod errors;
mod extensions;
mod network;
mod operation;
mod shutdown;
use pyo3::prelude::*;

#[pymodule(gil_used = false)]
fn _pyv8c(module: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = module.py();
    if unsafe { pyo3::ffi::PyInterpreterState_GetID(pyo3::ffi::PyInterpreterState_Get()) } != 0 {
        return Err(pyo3::exceptions::PyImportError::new_err(
            "subinterpreters are not supported",
        ));
    }
    module.add_class::<browser::Browser>()?;
    module.add_class::<browser::Profile>()?;
    module.add_class::<browser::Page>()?;
    module.add_class::<operation::OperationHandle>()?;
    module.add("NativeError", py.get_type::<errors::NativeError>())?;
    module.add_function(wrap_pyfunction!(shutdown::close_runtime, module)?)?;
    module.add_function(wrap_pyfunction!(shutdown::pending_async, module)?)?;
    let directory = py
        .import("pathlib")?
        .getattr("Path")?
        .call1((module.getattr("__file__")?,))?
        .getattr("parent")?;
    let state = Py::new(
        py,
        shutdown::InterpreterState::new(directory.str()?.to_str()?.to_owned()),
    )?;
    module.add("_state", state.clone_ref(py))?;
    py.import("atexit")?
        .call_method1("register", (module.getattr("close_runtime")?, state))?;
    Ok(())
}
