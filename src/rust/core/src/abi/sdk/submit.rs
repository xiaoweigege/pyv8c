//! Ordinary data enters the owner queue once. Evaluation continues on that turn.
use super::{
    operation::{Pending, Port, Producer, Ticket},
    *,
};
use crate::{
    abi::resources::{ResourceRequestView, snapshot},
    scheduler::{
        self, EvaluationPort, EvaluationTask, OwnerCommand,
        operations::{OperationKind, Submission},
    },
};
enum Input {
    Evaluate(String),
    Navigate(String),
    Request(Box<Result<crate::resources::ResourceRequest, ErrorCode>>),
}
impl Input {
    fn prepare(self, rt: &Runtime, deadline: u64) -> Result<(Ticket, Option<EvaluationTask>), i32> {
        engine::current(|e| {
            let target = e.page;
            match self {
                Self::Evaluate(source) => {
                    let (id, port, waiter) = rt.window_state(|s| {
                        let doc = s.lifecycle().current_document(target)?;
                        let realm = s.lifecycle().info(doc.document)?.realm;
                        if realm == 0 {
                            return Err(ErrorCode::StaleDocument);
                        }
                        let id = s.submit_operation(Submission {
                            target,
                            document: Some(doc),
                            deadline_ns: deadline,
                            kind: OperationKind::Embedder,
                            label: String::new(),
                        })?;
                        let (port, waiter) = s.watch_operation(id)?;
                        Ok((id, EvaluationPort::new(port, realm), waiter))
                    })?;
                    let task = port.claim(source).map_err(code)?;
                    Ok((
                        Ticket {
                            id,
                            waiter,
                            port: Port::Script(port),
                        },
                        Some(task),
                    ))
                }
                Self::Navigate(url) => {
                    let realm = e.realm(rt)?;
                    let (plan, id, port, waiter) =
                        rt.window_state(|s| s.submit_navigation(target, realm, &url, deadline))?;
                    e.fetch(rt, plan, deadline)?;
                    Ok((
                        Ticket {
                            id,
                            waiter,
                            port: Port::Data(port),
                        },
                        None,
                    ))
                }
                Self::Request(request) => {
                    let load =
                        rt.page_resource(target, deadline, (*request).map_err(code)?, false)?;
                    Ok((
                        Ticket {
                            id: load.operation,
                            waiter: load.waiter,
                            port: Port::Data(load.port),
                        },
                        None,
                    ))
                }
            }
        })
    }
}
fn submit(
    g: Option<&Group>,
    page: u64,
    timeout: u64,
    out: Option<&mut *const Pending>,
    input: impl FnOnce() -> Result<Input, i32>,
) -> i32 {
    call(|| {
        let g = g.ok_or(INVALID)?;
        let out = out.ok_or(INVALID)?;
        *out = std::ptr::null();
        let deadline = if timeout == 0 {
            0
        } else {
            (g.origin.elapsed().as_nanos() as u64)
                .checked_add(timeout)
                .ok_or(code(ErrorCode::Overflow))?
        };
        let input = input()?;
        let (trace, event) = match input {
            Input::Evaluate(_) => (
                scheduler::evaluation_trace_time().is_some(),
                "evaluation_prepared",
            ),
            Input::Request(_) => (scheduler::trace_time().is_some(), "resource_started"),
            _ => (false, "operation_prepared"),
        };
        let pending = Pending::new(trace);
        pending.trace("submitted", Default::default(), 0);
        let producer = Producer(pending.clone());
        let valid = page == g.id;
        g.inbox
            .submit(OwnerCommand {
                deadline,
                prepare: Box::new(move |rt, limit| {
                    let lease = producer;
                    let p = &lease.0;
                    if !p.begin() {
                        return None;
                    }
                    p.trace("owner_started", Default::default(), 0);
                    let prepared = if valid {
                        limit.map_err(code).and_then(|d| input.prepare(rt, d))
                    } else {
                        Err(CLOSED)
                    };
                    match prepared {
                        Ok((ticket, task)) => {
                            p.trace(event, ticket.id, 0);
                            p.finish(Ok(ticket));
                            if let Some(t) = &task {
                                scheduler::trace_evaluation(t.operation, "evaluation_selected")
                            }
                            task
                        }
                        Err(e) => {
                            p.finish(Err(e));
                            None
                        }
                    }
                }),
            })
            .map_err(code)?;
        *out = Arc::into_raw(pending);
        Ok(())
    })
}
unsafe fn text(p: *const c_char) -> Result<String, i32> {
    if p.is_null() {
        return Err(INVALID);
    }
    unsafe { CStr::from_ptr(p) }
        .to_str()
        .map(str::to_owned)
        .map_err(|_| INVALID)
}
#[unsafe(no_mangle)]
unsafe extern "C" fn nr_evaluate(
    g: Option<&Group>,
    page: u64,
    source: *const c_char,
    timeout: u64,
    out: Option<&mut *const Pending>,
) -> i32 {
    submit(g, page, timeout, out, || {
        unsafe { text(source) }.map(Input::Evaluate)
    })
}
#[unsafe(no_mangle)]
unsafe extern "C" fn nr_navigation_submit(
    g: Option<&Group>,
    page: u64,
    url: *const c_char,
    timeout: u64,
    out: Option<&mut *const Pending>,
) -> i32 {
    submit(g, page, timeout, out, || {
        unsafe { text(url) }.map(Input::Navigate)
    })
}
#[unsafe(no_mangle)]
unsafe extern "C" fn nr_request(
    g: Option<&Group>,
    page: u64,
    request: *const ResourceRequestView,
    timeout: u64,
    out: Option<&mut *const Pending>,
) -> i32 {
    submit(g, page, timeout, out, || {
        if request.is_null() {
            Err(INVALID)
        } else {
            Ok(Input::Request(Box::new(unsafe { snapshot(request) })))
        }
    })
}
