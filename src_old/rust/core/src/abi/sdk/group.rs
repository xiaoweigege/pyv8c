//! Cross-thread endpoint. Only the inbox, clock and join result leave the owner.
use super::*;
use crate::scheduler::{Inbox, OwnerCommand};
use std::{
    sync::mpsc,
    thread::{self, JoinHandle, ThreadId},
    time::Instant,
};
pub(super) fn on_owner() -> bool {
    engine::current(|_| Ok(())).is_ok()
}
pub(super) struct Group {
    pub id: u64,
    pub inbox: Arc<Inbox>,
    pub origin: Instant,
    owner: ThreadId,
    join: Mutex<Result<JoinHandle<i32>, i32>>,
}
impl Group {
    pub fn start(
        plan: Arc<ResolvedPlan>,
        diag: Arc<Diagnostics>,
        items: Vec<Entry>,
        network: Arc<HttpSession>,
    ) -> Result<Arc<Self>, i32> {
        let (tx, rx) = mpsc::sync_channel(1);
        let owner = thread::Builder::new()
            .name("pyv8c-owner".into())
            .spawn(move || {
                let rt = Runtime::new();
                let session = match engine::Session::open(&rt, plan, diag, items, network) {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                let id = session.page.id;
                session.run(&rt, || {
                    let ready = rt.window_state(|s| Ok((id, s.inbox(), s.clock_origin())))?;
                    tx.send(ready).map_err(|_| CLOSED)
                })
            })
            .map_err(|_| PANIC)?;
        let Ok((id, inbox, origin)) = rx.recv() else {
            return Err(owner.join().unwrap_or(PANIC));
        };
        Ok(Arc::new(Self {
            id,
            inbox,
            origin,
            owner: owner.thread().id(),
            join: Mutex::new(Ok(owner)),
        }))
    }
    pub fn is_owner(&self) -> bool {
        self.owner == thread::current().id()
    }
    pub fn invoke<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Runtime) -> Result<T, i32> + Send + 'static,
    ) -> Result<T, i32> {
        if self.is_owner() {
            return Err(INVALID);
        }
        let (tx, rx) = mpsc::sync_channel(1);
        self.inbox
            .submit(OwnerCommand {
                deadline: 0,
                prepare: Box::new(move |rt, _| {
                    let _ = tx.send(f(rt));
                    None
                }),
            })
            .map_err(code)?;
        rx.recv().map_err(|_| CLOSED)?
    }
}
impl Endpoint for Group {
    fn key(&self) -> usize {
        std::ptr::from_ref(self).addr()
    }
    fn signal(&self) -> i32 {
        match self.inbox.request_close() {
            Ok(()) | Err(ErrorCode::Closed) => 0,
            Err(e) => code(e),
        }
    }
    fn join(&self) -> i32 {
        if self.is_owner() {
            return INVALID;
        }
        let mut join = self.join.lock().unwrap();
        let status = match std::mem::replace(&mut *join, Err(PANIC)) {
            Ok(t) => t.join().unwrap_or(PANIC),
            Err(e) => e,
        };
        *join = Err(status);
        status
    }
}
#[unsafe(no_mangle)]
extern "C" fn nr_document_replace(
    group: Option<&Group>,
    page: u64,
    out: Option<&mut Reply>,
) -> i32 {
    call(|| {
        let g = group.ok_or(INVALID)?;
        let out = out.ok_or(INVALID)?;
        if page != g.id {
            return Err(CLOSED);
        }
        let result = g.invoke(|rt| Ok(engine::current(|s| s.reset(rt))))?;
        *out = match result {
            Ok(generation) => Reply::new(0, generation, vec![]),
            Err(e) => Reply::new(e, 0, vec![]),
        };
        Ok(())
    })
}
