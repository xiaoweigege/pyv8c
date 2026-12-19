//! A token lives with its V8 Promise handle. Only Rust interprets its phase.
#[repr(u32)]
#[derive(Clone, Copy)]
pub(crate) enum Phase {
    Candidate = 0,
    Queued = 1,
    Dispatching = 2,
    Outstanding = 3,
    Handled = 4,
    HandledQueued = 5,
    DispatchHandled = 6,
    Done = 7,
}
#[repr(u32)]
pub enum Action {
    Wait = 0,
    Queue = 1,
    DispatchUnhandled = 2,
    DispatchHandled = 3,
    Release = 4,
}

pub(crate) enum Signal {
    Collect,
    Catch,
    Checkpoint,
    Notify,
    Finish,
    PostFailed,
}

impl Phase {
    pub fn advance(&mut self, signal: Signal) -> Action {
        use Phase::*;
        // A catch before or during unhandledrejection suppresses the second event.
        let (next, action) = match (*self, signal) {
            (Done, _) => (Done, Action::Release),
            (Outstanding, Signal::Catch) => (Handled, Action::Wait),
            (Candidate | Queued, Signal::Catch) => (Done, Action::Release),
            (Dispatching, Signal::Catch) => (DispatchHandled, Action::Wait),
            (Candidate, Signal::Checkpoint) => (Queued, Action::Queue),
            (Handled, Signal::Checkpoint) => (HandledQueued, Action::Queue),
            (Queued, Signal::Notify) => (Dispatching, Action::DispatchUnhandled),
            (HandledQueued, Signal::Notify) => (Done, Action::DispatchHandled),
            (Dispatching, Signal::Finish) => (Outstanding, Action::Wait),
            (DispatchHandled, Signal::Finish) => (Done, Action::Release),
            (Queued, Signal::PostFailed) => (Candidate, Action::Wait),
            (HandledQueued, Signal::PostFailed) => (Handled, Action::Wait),
            _ => (*self, Action::Wait),
        };
        *self = next;
        action
    }
}

#[cfg(test)]
mod tests {
    use super::{Action as A, Phase as P, Signal as S};
    #[test]
    fn notification_and_late_handler_transitions() {
        let mut p = P::Candidate;
        assert!(matches!(p.advance(S::Checkpoint), A::Queue));
        assert!(matches!(p.advance(S::Notify), A::DispatchUnhandled));
        assert!(matches!(p.advance(S::Finish), A::Wait));
        assert!(matches!(p.advance(S::Catch), A::Wait));
        assert!(matches!(p.advance(S::Checkpoint), A::Queue));
        assert!(matches!(p.advance(S::Notify), A::DispatchHandled));
        assert!(matches!(p.advance(S::Finish), A::Release));
        assert!(matches!(p.advance(S::Collect), A::Release));
    }
    #[test]
    fn catch_before_or_during_notification_suppresses_handled_event() {
        let mut p = P::Candidate;
        assert!(matches!(p.advance(S::Catch), A::Release));
        assert!(matches!(p.advance(S::Checkpoint), A::Release));
        assert!(matches!(p.advance(S::Collect), A::Release));
        let mut p = P::Candidate;
        p.advance(S::Checkpoint);
        p.advance(S::Notify);
        assert!(matches!(p.advance(S::Catch), A::Wait));
        assert!(matches!(p.advance(S::Finish), A::Release));
    }
    #[test]
    fn failed_queue_post_retries_on_later_checkpoint() {
        let mut p = P::Candidate;
        assert!(matches!(p.advance(S::Checkpoint), A::Queue));
        assert!(matches!(p.advance(S::PostFailed), A::Wait));
        assert!(matches!(p.advance(S::Checkpoint), A::Queue));
    }
}
