//! One completion dispatcher per supported interpreter. No polling and no
//! thread per operation; native completion only enqueues an ordinary key.
use crate::errors::convert;
use pyo3::prelude::*;
use pyv8c_host_client::{CompletionQueue, Operation, protocol::Status};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::JoinHandle,
};

struct Pending {
    output: crate::network::Output,
    operation: Arc<Operation>,
    event_loop: Py<PyAny>,
    future: Py<PyAny>,
    deliver: Py<PyAny>,
}
pub struct Dispatcher {
    queue: Arc<CompletionQueue>,
    pending: Arc<Mutex<HashMap<u64, Pending>>>,
    worker: Mutex<Option<JoinHandle<()>>>,
    next: AtomicU64,
    closed: AtomicBool,
}
impl Dispatcher {
    pub fn new() -> pyv8c_host_client::error::Result<Arc<Self>> {
        let queue = CompletionQueue::new()?;
        let pending = Arc::new(Mutex::new(HashMap::<u64, Pending>::new()));
        let worker_queue = queue.clone();
        let worker_pending = pending.clone();
        let worker = std::thread::Builder::new()
            .name("pyv8c-completions".into())
            .spawn(move || {
                loop {
                    let key = match worker_queue.wait() {
                        Ok(key) => key,
                        Err(error) => {
                            if error.status != Status::Closed as i32 {
                                eprintln!("Completion dispatcher failed: {}", error.message);
                            }
                            break;
                        }
                    };
                    let value = worker_pending
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&key);
                    if let Some(value) = value {
                        deliver(value);
                    }
                }
                worker_queue.close();
                // Host close settles original waiters before dispatcher shutdown.
                let remaining =
                    std::mem::take(&mut *worker_pending.lock().unwrap_or_else(|e| e.into_inner()));
                for (_, value) in remaining {
                    deliver(value);
                }
            })
            .map_err(|e| pyv8c_host_client::error::Error {
                status: Status::Panic as i32,
                message: e.to_string(),
            })?;
        Ok(Arc::new(Self {
            queue,
            pending,
            worker: Mutex::new(Some(worker)),
            next: AtomicU64::new(1),
            closed: AtomicBool::new(false),
        }))
    }
    pub fn subscribe(
        &self,
        py: Python<'_>,
        operation: Arc<Operation>,
        output: crate::network::Output,
    ) -> PyResult<Py<PyAny>> {
        // Resolve the Python callback on the subscribing interpreter, outside the queue lock.
        let deliver = py.import("pyv8c.async_api")?.getattr("_deliver")?.unbind();
        let event_loop = py.import("asyncio")?.call_method0("get_running_loop")?;
        let future = event_loop.call_method0("create_future")?;
        let cancel = Py::new(
            py,
            Cancel {
                operation: operation.clone(),
            },
        )?;
        future.call_method1("add_done_callback", (cancel,))?;
        let key = self
            .next
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                current.checked_add(1)
            })
            .map_err(|_| pyo3::exceptions::PyOverflowError::new_err("completion id exhausted"))?;
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if self.closed.load(Ordering::Acquire) {
            return Err(pyo3::exceptions::PyRuntimeError::new_err(
                "async dispatcher closed",
            ));
        }
        // Native callbacks only enqueue a key. Hold the map lock until the
        // accepted key is visible to both delivery and shutdown.
        if let Err(error) = operation.subscribe(&self.queue, key) {
            drop(pending);
            return Err(convert(error));
        }
        pending.insert(
            key,
            Pending {
                output,
                operation,
                event_loop: event_loop.unbind(),
                future: future.clone().unbind(),
                deliver,
            },
        );
        Ok(future.unbind())
    }
    pub fn close(&self) -> pyv8c_host_client::error::Result<()> {
        {
            let _pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            self.closed.store(true, Ordering::Release);
        }
        self.queue.close();
        if let Some(worker) = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take()
            && worker.join().is_err()
        {
            return Err(pyv8c_host_client::error::Error {
                status: Status::Panic as i32,
                message: "Completion dispatcher panicked".into(),
            });
        }
        Ok(())
    }
    pub fn count(&self) -> usize {
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}
fn deliver(pending: Pending) {
    let result = pending.operation.notified_result();
    Python::attach(|py| {
        let delivered = (|| -> PyResult<()> {
            let callback = pending.deliver.bind(py);
            match pending.output.convert(py, result) {
                Ok(value) => {
                    pending.event_loop.call_method1(
                        py,
                        "call_soon_threadsafe",
                        (callback, pending.future.clone_ref(py), value, py.None()),
                    )?;
                }
                Err(error) => {
                    pending.event_loop.call_method1(
                        py,
                        "call_soon_threadsafe",
                        (
                            callback,
                            pending.future.clone_ref(py),
                            py.None(),
                            error.into_value(py),
                        ),
                    )?;
                }
            }
            Ok(())
        })();
        if let Err(error) = delivered {
            let closed = pending
                .event_loop
                .call_method0(py, "is_closed")
                .and_then(|v| v.extract::<bool>(py))
                .unwrap_or(false);
            let _ = pending.operation.cancel();
            if !closed {
                error.write_unraisable(py, Some(pending.future.bind(py)));
            }
        }
    });
}
#[pyclass]
struct Cancel {
    operation: Arc<Operation>,
}
#[pymethods]
impl Cancel {
    fn __call__(&self, future: Bound<'_, PyAny>) -> PyResult<()> {
        if future.call_method0("cancelled")?.extract::<bool>()? {
            self.operation.cancel().map_err(convert)?;
        }
        Ok(())
    }
}
