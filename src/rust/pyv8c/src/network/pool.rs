//! No Python API on Tokio threads. Every accepted ticket is consumed once,
//! including when the queue closes or the callback panics.
use super::{Callbacks, Registration};
use pyo3::prelude::*;
use pyv8c_host_client::{
    error,
    network::{Active, Bytes, Finish, Header, Request, Ticket},
    protocol::Status,
};
use std::{
    collections::HashMap,
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, LazyLock, Mutex, Weak,
        mpsc::{self, SyncSender},
    },
    thread::JoinHandle,
};
struct Work {
    registration: Weak<Registration>,
    request: Request,
    ticket: Ticket,
}
impl Work {
    fn run(self) {
        let Self {
            registration,
            request,
            ticket,
        } = self;
        if !ticket.active() {
            return;
        }
        let Some(reg) = registration.upgrade() else {
            return;
        };
        let result =
            Python::attach(|py| crate::extensions::scoped(|| reg.invoke(py, request, &ticket)));
        // Don't retain a late exception (and its traceback) on a cancelled handle.
        if !ticket.active() {
            return;
        }
        match result {
            Ok(None) => ticket.reply(0, &[], &[]),
            Ok(Some((status, headers, body))) => ticket.reply(status, &headers, &body),
            Err(error) => {
                let _ = reg.error.set(error);
            }
        }
    }
}
#[derive(Default)]
struct Pool {
    closed: bool,
    next: u64,
    registrations: HashMap<u64, Weak<Registration>>,
    sender: Option<SyncSender<Work>>,
    threads: Vec<JoinHandle<()>>,
}
static POOL: LazyLock<Mutex<Pool>> = LazyLock::new(Default::default);
fn pool() -> std::sync::MutexGuard<'static, Pool> {
    POOL.lock().unwrap_or_else(|e| e.into_inner())
}
pub(super) fn register(callbacks: Weak<Callbacks>) -> PyResult<Arc<Registration>> {
    let mut p = pool();
    if p.closed {
        return Err(pyo3::exceptions::PyRuntimeError::new_err("runtime closed"));
    }
    if p.sender.is_none() {
        let (tx, rx) = mpsc::sync_channel::<Work>(64);
        let rx = Arc::new(Mutex::new(rx));
        for index in 0..4 {
            let queue = rx.clone();
            let thread = std::thread::Builder::new()
                .name(format!("pyv8c-loader-{index}"))
                .spawn(move || {
                    loop {
                        let next = queue.lock().unwrap_or_else(|e| e.into_inner()).recv();
                        let Ok(work) = next else { break };
                        if catch_unwind(AssertUnwindSafe(|| work.run())).is_err() {
                            eprintln!("Python network callback worker panicked");
                        }
                    }
                })?;
            p.threads.push(thread);
        }
        p.sender = Some(tx);
    }
    p.next = p
        .next
        .checked_add(1)
        .ok_or_else(|| pyo3::exceptions::PyOverflowError::new_err("hook id exhausted"))?;
    let reg = Arc::new(Registration {
        id: p.next,
        callbacks,
        error: Default::default(),
    });
    p.registrations.insert(reg.id, Arc::downgrade(&reg));
    Ok(reg)
}
pub(super) fn remove(id: u64) {
    pool().registrations.remove(&id);
}
pub(super) unsafe extern "C" fn submit(
    id: u64,
    url: Bytes,
    method: Bytes,
    headers: *const Header,
    count: usize,
    body: Bytes,
    ptr: *mut c_void,
    finish: Finish,
    active: Active,
) -> i32 {
    let prepared = catch_unwind(AssertUnwindSafe(|| {
        let (registration, sender) = {
            let p = pool();
            (p.registrations.get(&id)?.clone(), p.sender.clone()?)
        };
        let request = unsafe { Request::copy(url, method, headers, count, body) };
        Some((registration, sender, request))
    }));
    let Ok(Some((registration, sender, request))) = prepared else {
        return Status::ProviderFailure as i32;
    };
    let Some(ticket) = (unsafe { Ticket::new(ptr, finish, active) }) else {
        return Status::InvalidArgument as i32;
    };
    if let Err(error) = sender.try_send(Work {
        registration,
        request,
        ticket,
    }) {
        let rejected = match error {
            mpsc::TrySendError::Full(w) | mpsc::TrySendError::Disconnected(w) => w,
        };
        // Nonzero return leaves ownership with the submitting core.
        rejected.ticket.reject();
        return Status::Overflow as i32;
    }
    0
}
pub fn shutdown() -> error::Result<()> {
    let workers = {
        let mut p = pool();
        p.closed = true;
        p.sender.take();
        std::mem::take(&mut p.threads)
    };
    let mut failed = false;
    for w in workers {
        failed |= w.join().is_err();
    }
    error::check(if failed { Status::Panic as i32 } else { 0 })
}
