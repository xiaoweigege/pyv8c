//! One socket task per resource ticket. Only owned commands and events cross threads.
use super::{
    ResourceJob, ResourceRequest, StartResult,
    http::{HttpProvider, TaskJob},
};
use crate::{
    error::ErrorCode,
    scheduler::{OperationPort, operations::OperationHandle},
};
use futures_util::SinkExt;
use std::sync::Arc;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use wreq::{
    Client, Uri,
    ws::message::{CloseFrame, Message},
};

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum EventKind {
    Open = 1,
    Text = 2,
    Binary = 3,
    Close = 4,
    Error = 5,
}
pub type Listener = Arc<dyn Fn(OperationHandle, EventKind, &[u8]) + Send + Sync>;
pub struct Event {
    pub kind: EventKind,
    pub data: Vec<u8>,
    _capacity: OwnedSemaphorePermit,
}
#[derive(PartialEq)]
enum Phase {
    Connecting,
    Open,
    Closing,
}
pub struct SocketJob {
    task: TaskJob,
    commands: mpsc::Sender<Message>,
    phase: Phase,
    limit: usize,
    pub listener: Listener,
}
impl ResourceJob for SocketJob {
    fn socket(&mut self) -> Option<&mut SocketJob> {
        Some(self)
    }
    fn cancel(&mut self) -> Result<(), i32> {
        self.task.cancel()
    }
    fn release(self: Box<Self>) -> Result<(), i32> {
        Ok(())
    }
}
impl SocketJob {
    pub fn opened(&mut self) {
        self.phase = Phase::Open;
    }
    pub fn send(&mut self, kind: EventKind, data: &[u8], code: u16) -> Result<(), ErrorCode> {
        match self.phase {
            Phase::Connecting => return Err(ErrorCode::Pending),
            Phase::Closing => return Err(ErrorCode::Closed),
            Phase::Open => {}
        }
        if kind != EventKind::Close && data.len() > self.limit {
            return Err(ErrorCode::Overflow);
        }
        let text = || {
            std::str::from_utf8(data)
                .map(str::to_owned)
                .map_err(|_| ErrorCode::InvalidArgument)
        };
        let message = match kind {
            EventKind::Text => Message::text(text()?),
            EventKind::Binary => Message::binary(data.to_vec()),
            EventKind::Close
                if (code == 1000 || (3000..=4999).contains(&code)) && data.len() <= 123 =>
            {
                Message::Close(Some(CloseFrame {
                    code: code.into(),
                    reason: text()?.into(),
                }))
            }
            _ => return Err(ErrorCode::InvalidArgument),
        };
        self.commands
            .try_send(message)
            .map_err(|error| match error {
                mpsc::error::TrySendError::Full(_) => ErrorCode::Overflow,
                mpsc::error::TrySendError::Closed(_) => ErrorCode::Closed,
            })?;
        if kind == EventKind::Close {
            self.phase = Phase::Closing;
        }
        Ok(())
    }
}
impl HttpProvider {
    pub(super) fn connect(
        &self,
        request: ResourceRequest,
        port: &OperationPort,
        listener: Listener,
    ) -> StartResult {
        let (commands, rx) = mpsc::channel(16);
        let client = self.client.clone();
        let limit = self.max_body;
        let task = self.spawn(
            port,
            drive(client, self.jar.clone(), request, limit, rx, port.clone()),
        );
        StartResult {
            error: 0,
            job: Some(Box::new(SocketJob {
                task,
                commands,
                phase: Phase::Connecting,
                limit,
                listener,
            })),
        }
    }
}
async fn drive(
    client: Client,
    jar: super::cookies::Jar,
    request: ResourceRequest,
    limit: usize,
    mut commands: mpsc::Receiver<Message>,
    port: OperationPort,
) -> Result<Vec<u8>, ErrorCode> {
    let request = super::policy::Request::new(request, jar, true)?;
    let mut target = request.url.clone();
    target
        .set_scheme(if request.url.scheme() == "https" {
            "wss"
        } else {
            "ws"
        })
        .map_err(|_| ErrorCode::InvalidArgument)?;
    let uri: Uri = target
        .as_str()
        .parse()
        .map_err(|_| ErrorCode::InvalidArgument)?;
    let mut builder = client
        .websocket(uri)
        .max_message_size(limit)
        .max_frame_size(limit.max(125));
    let mut protocols = Vec::new();
    for (name, value) in request.headers()? {
        match name.as_str() {
            "sec-websocket-protocol" => {
                for item in value.split(',').map(str::trim) {
                    if !super::token(item) || protocols.iter().any(|p| p == item) {
                        return Err(ErrorCode::InvalidArgument);
                    }
                    protocols.push(item.to_owned());
                }
            }
            key if key.starts_with("sec-websocket-") => return Err(ErrorCode::InvalidArgument),
            _ => builder = builder.header(name, value),
        }
    }
    if !protocols.is_empty() {
        builder = builder.protocols(protocols);
    }
    let response = builder.send().await.map_err(super::http::transport_error)?;
    let headers = response.headers().clone();
    let mut socket = response
        .into_websocket()
        .await
        .map_err(super::http::transport_error)?;
    if !port.is_active() {
        return Err(ErrorCode::Closed);
    }
    request.accept(&headers)?;
    let capacity = Arc::new(Semaphore::new(16));
    // Each outstanding owner delivery holds one permit until dispatch or retirement.
    // A slow owner applies backpressure without dropping frames or blocking its thread.
    let emit = async |kind, data| {
        let permit = capacity
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| ErrorCode::Closed)?;
        port.socket_event(Event {
            kind,
            data,
            _capacity: permit,
        })
    };
    let protocol = socket
        .protocol()
        .map_or_else(Vec::new, |p| p.as_bytes().to_vec());
    emit(EventKind::Open, protocol).await?;
    let mut closing = false;
    loop {
        tokio::select! {
            command = commands.recv(), if !closing => {
                let command = command.ok_or(ErrorCode::Closed)?;
                closing = matches!(command, Message::Close(_));
                socket.send(command).await.map_err(super::http::transport_error)?;
            }
            incoming = socket.recv() => {
                let message = incoming.ok_or(ErrorCode::ProviderFailure)?.map_err(super::http::transport_error)?;
                match message {
                    Message::Text(value) => emit(EventKind::Text, value.as_bytes().to_vec()).await?,
                    Message::Binary(value) => emit(EventKind::Binary, value.to_vec()).await?,
                    Message::Ping(_) => socket.flush().await.map_err(super::http::transport_error)?,
                    Message::Pong(_) => {},
                    Message::Close(frame) => {
                        if !closing {
                            socket.flush().await.map_err(super::http::transport_error)?;
                        }
                        let mut data = Vec::new();
                        if let Some(frame) = frame {
                            data.extend(u16::from(frame.code).to_le_bytes());
                            data.extend(frame.reason.as_bytes());
                        }
                        return Ok(data);
                    }
                }
            }
        }
    }
}
