use super::*;
impl State {
    pub fn watch_operation(
        &mut self,
        operation: OperationHandle,
    ) -> Result<(OperationPort, Arc<OperationWaiter>), ErrorCode> {
        let info = self.operation_info(operation)?;
        if self.waiters.contains_key(&operation.id) {
            return Err(ErrorCode::AlreadySettled);
        }
        let kind = self.operations.kind(&self.lifecycle, operation)?;
        let (registration, port) = Registration::new(self.inbox.clone(), operation, kind);
        let waiter = registration.waiter.clone();
        self.waiters.insert(operation.id, registration);
        if info.state != crate::scheduler::operations::OperationState::Pending as u32 {
            self.operations.notify_terminal(operation);
        }
        Ok((port, waiter))
    }
    pub(in crate::runtime) fn route_to_owner(&mut self, id: u64) -> Result<(), ErrorCode> {
        self.waiters
            .get_mut(&id)
            .ok_or(ErrorCode::AlreadySettled)?
            .deliver_on_owner = true;
        Ok(())
    }
    pub(in crate::runtime) fn collect_waiters(&mut self) -> Vec<Settlement> {
        let mut settled = vec![];
        if self.operations.next_deadline().is_some() {
            self.expire_operations();
        }
        while let Some(id) = self.operations.pop_ready() {
            let Some(registration) = self.waiters.remove(&id) else {
                continue;
            };
            let operation = registration.operation;
            let result = self.operations.take(
                &self.lifecycle,
                operation,
                self.operations.now_ns(),
                self.closed,
            );
            settled.push(Settlement {
                registration,
                result,
                job: self.resources.take(operation),
            });
        }
        settled
    }
    pub fn expire_operations(&mut self) -> u64 {
        self.operations.expire(self.operations.now_ns())
    }
    pub fn next_deadline(&self) -> Option<u64> {
        self.operations.next_deadline()
    }
    pub fn scheduler_stats(&self) -> SchedulerStats {
        self.inbox.stats(self.waiters.len())
    }
    pub fn clock_origin(&self) -> std::time::Instant {
        self.operations.start
    }
    pub fn operation_now_ns(&self) -> u64 {
        self.operations.now_ns()
    }
    pub fn stop_requested_operations(&mut self) {
        self.operations
            .cancel_all(&self.lifecycle, self.operations.now_ns());
    }
    pub fn submit_operation(&mut self, input: Submission) -> Result<OperationHandle, ErrorCode> {
        if self.inbox.close_requested() {
            return Err(ErrorCode::Closed);
        }
        self.operations
            .submit(&self.lifecycle, input, self.operations.now_ns())
    }
    pub fn finish_operation(
        &mut self,
        handle: OperationHandle,
        error: i32,
        data: impl Into<Vec<u8>>,
    ) -> Result<(), ErrorCode> {
        self.operations.finish(
            &self.lifecycle,
            handle,
            error,
            data,
            self.operations.now_ns(),
        )
    }
    pub fn cancel_operation(&mut self, handle: OperationHandle) -> Result<(), ErrorCode> {
        self.operations
            .cancel(&self.lifecycle, handle, self.operations.now_ns())
    }
    pub fn operation_info(&mut self, handle: OperationHandle) -> Result<OperationInfo, ErrorCode> {
        self.operations
            .info(&self.lifecycle, handle, self.operations.now_ns())
    }
    pub fn take_operation(&mut self, handle: OperationHandle) -> Result<TakenOperation, ErrorCode> {
        self.operation_info(handle)?;
        if self.waiters.contains_key(&handle.id) {
            return Err(ErrorCode::InvalidArgument);
        }
        self.operations.take(
            &self.lifecycle,
            handle,
            self.operations.now_ns(),
            self.closed,
        )
    }
    pub fn sweep_operations(&mut self) -> u64 {
        self.operations
            .reconcile(&self.lifecycle, self.operations.now_ns())
    }
    pub fn operation_stats(&self) -> OperationStats {
        self.operations.stats()
    }
}
