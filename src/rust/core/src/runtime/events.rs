//! Synchronous listener delivery. No State guard or event borrow crosses user code.
use super::Runtime;
use crate::{
    error::ErrorCode,
    events::{DispatchMode, EventState, Invocation, Kind},
};
use std::cell::Cell;

struct DispatchGuard<'a>(&'a Cell<EventState>);
impl Drop for DispatchGuard<'_> {
    fn drop(&mut self) {
        let mut state = self.0.get();
        state.end();
        self.0.set(state);
    }
}
impl Runtime {
    pub(crate) fn dispatch_event(
        &self,
        event: &Cell<EventState>,
        realm: u64,
        mode: DispatchMode,
        kind: Kind,
        mut invoke: impl FnMut(Invocation) -> Result<bool, ErrorCode>,
    ) -> Result<(), i32> {
        let mut initial = event.get();
        if !initial.begin(mode.trusted()) {
            return Err(ErrorCode::AlreadySettled as i32);
        }
        event.set(initial);
        let _reset = DispatchGuard(event);
        let mut start = Some((mode, kind));
        let mut cursor = None;
        loop {
            let mut next = None;
            let status = self.access(false, |s| {
                if s.inbox().close_requested() {
                    return ErrorCode::Closed as i32;
                }
                let dom = s.dom_mut();
                if let Some((mode, kind)) = start.take() {
                    cursor = mode.start(dom, realm, kind, initial.bubbles);
                }
                let Some(dispatch) = cursor.as_mut() else {
                    return ErrorCode::InvalidArgument as i32;
                };
                next = dispatch.next(dom);
                0
            });
            if status != 0 {
                return Err(status);
            }
            let Some(call) = next else {
                return Ok(());
            };
            event.set(EventState {
                phase: call.phase,
                bubbles: call.bubbles,
                ..event.get()
            });
            let handler = call.handler;
            let returned_false = invoke(call).map_err(|e| e as i32)?;
            let mut current = event.get();
            current.cancel(false, handler, returned_false);
            event.set(current);
        }
    }
}

#[test]
fn nested_dispatch_rejects_reuse_and_resets_after_termination() {
    use crate::events::{Key, Target};
    let rt = Runtime::new();
    let target = Target::Window(1);
    let kind = Kind::Load;
    assert_eq!(
        rt.access(false, |s| {
            let dom = s.dom_mut();
            dom.document(1, true);
            dom.events
                .add(target, kind.clone(), Key::Handler, false)
                .unwrap();
            0
        }),
        0
    );
    let event = Cell::new(EventState {
        cancelable: true,
        ..Default::default()
    });
    let dispatch = |callback: &mut dyn FnMut(Invocation) -> Result<bool, ErrorCode>| {
        rt.dispatch_event(
            &event,
            1,
            DispatchMode::Script(target),
            kind.clone(),
            callback,
        )
    };
    assert_eq!(
        dispatch(&mut |_| {
            assert_eq!(event.get().phase, 2);
            assert_eq!(
                rt.dispatch_event(
                    &event,
                    1,
                    DispatchMode::Script(target),
                    kind.clone(),
                    |_| panic!()
                ),
                Err(ErrorCode::AlreadySettled as i32)
            );
            Err(ErrorCode::Closed)
        }),
        Err(ErrorCode::Closed as i32)
    );
    assert_eq!(event.get().phase, 0);
    dispatch(&mut |_| Ok(true)).unwrap();
    assert!(event.get().canceled);
}
