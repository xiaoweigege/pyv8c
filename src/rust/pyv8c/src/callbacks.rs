//! The extension accepts only the main interpreter. Keep its references here,
//! never in a page job, network hook or host completion. The Profile owns the
//! actual override/loader functions; registered proxies preserve GC visibility.
use crate::NativeError;
use pyo3::prelude::*;
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, MutexGuard},
};

#[derive(Default)]
struct Registry {
    next: u64,
    entries: HashMap<u64, Py<PyAny>>,
}

fn registry() -> MutexGuard<'static, Registry> {
    static REGISTRY: LazyLock<Mutex<Registry>> = LazyLock::new(Default::default);
    REGISTRY.lock().unwrap_or_else(|e| e.into_inner())
}

/// A non-cloneable lease. Dropping the owning closure revokes its ID, including
/// failed submissions, cancelled operations and partially started owners.
pub(crate) struct CallbackId(u64);

impl CallbackId {
    pub fn register(callback: Py<PyAny>) -> PyResult<Self> {
        let mut registry = registry();
        let id = registry
            .next
            .checked_add(1)
            .ok_or_else(|| NativeError::new_err("Callback identifiers exhausted"))?;
        registry.next = id;
        registry.entries.insert(id, callback);
        Ok(Self(id))
    }

    pub fn invoke<T>(
        &self,
        run: impl FnOnce(&Bound<'_, PyAny>) -> PyResult<T>,
    ) -> Result<T, String> {
        Python::try_attach(|py| {
            // Retain a local reference, then release the lock before calling
            // Python, extracting the result or formatting an exception.
            let callback = registry()
                .entries
                .get(&self.0)
                .map(|value| value.clone_ref(py));
            let callback = callback.ok_or_else(|| "Callback has expired".to_owned())?;
            run(callback.bind(py)).map_err(|e| e.to_string())
        })
        .ok_or_else(|| "Python interpreter is closing".to_owned())?
    }
}

impl Drop for CallbackId {
    fn drop(&mut self) {
        let callback = registry().entries.remove(&self.0);
        // A decref can reenter extension code. PyO3 defers it if detached.
        drop(callback);
    }
}
