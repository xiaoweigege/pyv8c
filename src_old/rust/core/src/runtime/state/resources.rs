use super::*;
impl State {
    pub fn install_provider(
        &mut self,
        provider: Arc<dyn ResourceProvider>,
    ) -> Result<(), ErrorCode> {
        self.resources.install(provider)
    }
    pub fn attach_http(
        &mut self,
        profile: Handle,
        provider: Arc<crate::resources::http::HttpSession>,
    ) -> Result<(), ErrorCode> {
        self.validate_profile(profile)?;
        self.resources.attach_http(profile, provider)
    }
    pub fn configure_http(
        &mut self,
        profile: Handle,
        client: wreq::Client,
        max_body: usize,
    ) -> Result<(), ErrorCode> {
        self.validate_profile(profile)?;
        self.resources.configure_http(profile, client, max_body)
    }
    fn validate_profile(&self, profile: Handle) -> Result<(), ErrorCode> {
        if self.inbox.close_requested() {
            return Err(ErrorCode::Closed);
        }
        if self.lifecycle.info(profile)?.kind
            != crate::runtime::lifecycle::ObjectKind::Profile as u32
        {
            return Err(ErrorCode::InvalidArgument);
        }
        Ok(())
    }
    pub fn provider(&self, target: Handle) -> Result<Arc<dyn ResourceProvider>, ErrorCode> {
        self.resources.provider(&self.lifecycle, target)
    }
    pub fn socket_listener(
        &mut self,
        operation: OperationHandle,
        kind: EventKind,
    ) -> Result<Option<Listener>, ErrorCode> {
        if self.inbox.close_requested()
            || !self
                .operations
                .pending(&self.lifecycle, operation, self.operation_now_ns())?
        {
            return Ok(None);
        }
        let socket = self.resources.socket(operation)?;
        if kind == EventKind::Open {
            self.operations
                .set_socket_deadline(&self.lifecycle, operation, 0)?;
            socket.opened();
        }
        Ok(Some(socket.listener.clone()))
    }
    pub fn socket_send(
        &mut self,
        operation: OperationHandle,
        kind: EventKind,
        data: &[u8],
        code: u16,
        deadline: u64,
    ) -> Result<(), ErrorCode> {
        let now = self.operation_now_ns();
        if self.inbox.close_requested()
            || !self.operations.pending(&self.lifecycle, operation, now)?
        {
            return Err(ErrorCode::Closed);
        }
        if kind == EventKind::Close && deadline != 0 && deadline <= now {
            return Err(ErrorCode::TimedOut);
        }
        self.resources.socket(operation)?.send(kind, data, code)?;
        if kind == EventKind::Close {
            let until = if deadline == 0 {
                now.saturating_add(5_000_000_000)
            } else {
                deadline
            };
            self.operations
                .set_socket_deadline(&self.lifecycle, operation, until)?;
        }
        Ok(())
    }
    pub fn resource_started(&mut self) {
        self.resources.started();
    }
    pub fn bind_resource(&mut self, operation: OperationHandle, job: Job) {
        self.resources.bind(operation, job);
    }
    pub fn resource_start_failed(&mut self, error: i32) {
        self.resources.start_failed(error);
    }
    pub fn resource_released(&mut self, cancelled: bool) {
        self.resources.released(cancelled);
    }
    pub fn cleanup_failed(&mut self, error: i32) {
        self.resources.cleanup_failed(error);
    }
    pub fn resource_stats(&self) -> ResourceStats {
        self.resources.stats()
    }
    pub fn closing_provider(&mut self) -> crate::resources::Shutdown {
        if self.closed {
            self.resources.take_providers()
        } else {
            Default::default()
        }
    }
}
