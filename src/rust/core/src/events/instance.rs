#[derive(Default, Clone, Copy)]
pub struct EventState {
    pub bubbles: bool,
    pub cancelable: bool,
    pub composed: bool,
    pub trusted: bool,
    pub canceled: bool,
    pub phase: u32,
    pub dispatching: bool,
}
impl EventState {
    pub fn begin(&mut self, trusted: bool) -> bool {
        if self.dispatching {
            return false;
        }
        self.dispatching = true;
        self.trusted = trusted;
        true
    }
    pub fn end(&mut self) {
        self.phase = 0;
        self.dispatching = false;
    }
    pub fn cancel(&mut self, prevent: bool, handler: bool, returned_false: bool) {
        self.canceled |= self.cancelable && (prevent || (handler && returned_false));
    }
}
