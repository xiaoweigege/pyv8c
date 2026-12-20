//! One immutable client per Profile, one lazy I/O executor per Browser.
use super::{
    ResourceJob, ResourceProvider, ResourceRequest, StartResult, cache::Cache, cookies::Jar,
    hook::Hook, policy::Request, preflight::Permissions,
};
use crate::{error::ErrorCode, scheduler::OperationPort};
use bytes::Bytes;
use http_body_util::BodyExt;
use std::{
    sync::{Arc, OnceLock},
    time::Instant,
};
use tokio::{runtime::Handle, task::JoinHandle};
use wreq::{Client, Method, Proxy, Uri, redirect::Policy, tls::trust::CertStore};
use wreq_util::Emulation;

#[derive(Default)]
struct NetworkState {
    defaults: Arc<Vec<(String, String)>>,
    cache: Cache,
    permissions: Permissions,
}
impl NetworkState {
    fn apply_defaults(&self, headers: &mut Vec<(String, String)>) {
        for (name, value) in self.defaults.iter() {
            if !headers
                .iter()
                .any(|(key, _)| key.eq_ignore_ascii_case(name))
            {
                headers.push((name.clone(), value.clone()));
            }
        }
    }
}
#[derive(Clone, Copy)]
pub(super) struct Hop<'a> {
    pub url: &'a url::Url,
    pub method: &'a str,
    pub headers: &'a [(String, String)],
    pub body: &'a Bytes,
}
impl Hop<'_> {
    async fn send(self, client: &Client) -> Result<wreq::Response, ErrorCode> {
        let uri: Uri = self
            .url
            .as_str()
            .parse()
            .map_err(|_| ErrorCode::InvalidArgument)?;
        let method =
            Method::from_bytes(self.method.as_bytes()).map_err(|_| ErrorCode::InvalidArgument)?;
        let mut builder = client.request(method, uri);
        for (name, value) in self.headers {
            builder = builder.header(name.as_str(), value.as_str());
        }
        if !self.body.is_empty() {
            builder = builder.body(self.body.clone());
        }
        builder.send().await.map_err(transport_error)
    }
}

#[derive(Default)]
pub struct HttpConfig<'a> {
    pub proxy: &'a str,
    pub ca: &'a [u8],
    pub chrome_major: u32,
    pub max_body: usize,
}

#[derive(Default)]
pub struct Executor(OnceLock<Result<tokio::runtime::Runtime, ErrorCode>>);
impl Executor {
    pub fn provider(
        &self,
        client: Client,
        max_body: usize,
        defaults: Arc<Vec<(String, String)>>,
    ) -> Result<Arc<HttpProvider>, ErrorCode> {
        let runtime = self
            .0
            .get_or_init(|| {
                tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .thread_name("pyv8c-http")
                    .enable_all()
                    .build()
                    .map_err(|_| ErrorCode::ProviderFailure)
            })
            .as_ref()
            .map_err(|e| *e)?;
        Ok(Arc::new(HttpProvider::new(
            client,
            runtime.handle().clone(),
            max_body,
            defaults,
        )))
    }
}

// A Profile shares transport state only. Jobs and completion ports remain local
// to the page Runtime that submitted them. No V8 or owner pointers cross groups.
pub struct HttpSession {
    pub(crate) defaults: Arc<Vec<(String, String)>>,
    provider: OnceLock<Result<Arc<HttpProvider>, ErrorCode>>,
    executor: Arc<Executor>,
}
impl HttpSession {
    pub fn new(executor: Arc<Executor>) -> Self {
        Self {
            executor,
            defaults: Arc::default(),
            provider: OnceLock::new(),
        }
    }
    fn provider(&self) -> Result<Arc<HttpProvider>, ErrorCode> {
        self.provider
            .get_or_init(|| {
                let config = HttpConfig::default();
                self.executor
                    .provider(config.client()?, config.max_body, self.defaults.clone())
            })
            .clone()
    }
}

// Attach the shared session at page creation. Build the client only on first
// use, inside provider_call and outside the Runtime state lock.
impl ResourceProvider for HttpSession {
    fn start_socket(
        &self,
        request: ResourceRequest,
        port: &OperationPort,
        listener: super::websocket::Listener,
    ) -> StartResult {
        match self.provider() {
            Ok(provider) => provider.start_socket(request, port, listener),
            Err(error) => StartResult {
                error: error as i32,
                job: None,
            },
        }
    }
    fn start(&self, request: ResourceRequest, port: &OperationPort) -> StartResult {
        match self.provider() {
            Ok(provider) => provider.start(request, port),
            Err(error) => StartResult {
                error: error as i32,
                job: None,
            },
        }
    }
    fn close(&self) -> Result<(), i32> {
        Ok(())
    }
}

pub struct HttpProvider {
    pub(super) client: Client,
    pub(super) jar: Jar,
    network: Arc<NetworkState>,
    executor: Handle,
    pub(super) max_body: usize,
}
impl HttpConfig<'_> {
    pub fn client(&self) -> Result<Client, ErrorCode> {
        let builder = match self.chrome_major {
            0 => Client::builder(),
            149 => Client::builder().emulation(Emulation::Chrome149),
            _ => return Err(ErrorCode::NotSupported),
        };
        let mut builder = builder.redirect(Policy::none()).no_proxy();
        if !self.ca.is_empty() {
            let store =
                CertStore::from_pem_stack(self.ca).map_err(|_| ErrorCode::InvalidArgument)?;
            builder = builder.tls_cert_store(store);
        }
        if !self.proxy.is_empty() {
            builder =
                builder.proxy(Proxy::all(self.proxy).map_err(|_| ErrorCode::InvalidArgument)?);
        }
        builder.build().map_err(|_| ErrorCode::ProviderFailure)
    }
}
impl HttpProvider {
    fn new(
        client: Client,
        executor: Handle,
        max_body: usize,
        defaults: Arc<Vec<(String, String)>>,
    ) -> Self {
        Self {
            client,
            executor,
            jar: Jar::default(),
            network: Arc::new(NetworkState {
                defaults,
                ..Default::default()
            }),
            max_body: if max_body == 0 {
                64 * 1024 * 1024
            } else {
                max_body
            },
        }
    }
}
// Tokio catches task panics. Notify the original waiter even with no deadline.
struct Completion(OperationPort);
impl Drop for Completion {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let _ = self.0.finish(ErrorCode::Panic as i32, Vec::new());
        }
    }
}
pub(super) struct TaskJob(JoinHandle<()>);
impl HttpProvider {
    // HTTP and upgraded connections share the same terminal delivery and panic guard.
    pub(super) fn spawn(
        &self,
        port: &OperationPort,
        work: impl Future<Output = Result<Vec<u8>, ErrorCode>> + Send + 'static,
    ) -> TaskJob {
        let port = port.clone();
        TaskJob(self.executor.spawn(async move {
            let completion = Completion(port);
            let (error, data) = match work.await {
                Ok(bytes) => (0, bytes),
                Err(code) => (code as i32, Vec::new()),
            };
            let _ = completion.0.finish(error, data);
        }))
    }
}
impl Drop for TaskJob {
    fn drop(&mut self) {
        // External settlement must not detach an in-flight task.
        self.0.abort();
    }
}
impl ResourceJob for TaskJob {
    fn cancel(&mut self) -> Result<(), i32> {
        self.0.abort();
        Ok(())
    }
    fn release(self: Box<Self>) -> Result<(), i32> {
        Ok(())
    }
}
impl ResourceProvider for HttpProvider {
    fn start_socket(
        &self,
        request: ResourceRequest,
        port: &OperationPort,
        listener: super::websocket::Listener,
    ) -> StartResult {
        self.connect(request, port, listener)
    }
    fn start(&self, request: ResourceRequest, port: &OperationPort) -> StartResult {
        let session = Session {
            client: self.client.clone(),
            network: self.network.clone(),
            port: port.clone(),
            limit: self.max_body,
            hook: request.policy.hook,
        };
        let jar = self.jar.clone();
        let task = self.spawn(port, async move {
            session.run(Request::new(request, jar, false)?).await
        });
        StartResult {
            error: 0,
            job: Some(Box::new(task)),
        }
    }
    fn close(&self) -> Result<(), i32> {
        Ok(())
    }
}
pub(super) fn transport_error(error: wreq::Error) -> ErrorCode {
    if error.is_timeout() {
        ErrorCode::TimedOut
    } else if error.is_builder() {
        ErrorCode::InvalidArgument
    } else {
        ErrorCode::ProviderFailure
    }
}
fn field(out: &mut Vec<u8>, bytes: &[u8]) -> Result<(), ErrorCode> {
    let len = u32::try_from(bytes.len()).map_err(|_| ErrorCode::Overflow)?;
    out.extend(len.to_le_bytes());
    out.extend_from_slice(bytes);
    Ok(())
}
struct Session {
    client: Client,
    network: Arc<NetworkState>,
    port: OperationPort,
    limit: usize,
    hook: Option<Hook>,
}
impl Session {
    fn active(&self) -> Result<(), ErrorCode> {
        self.port.is_active().then_some(()).ok_or(ErrorCode::Closed)
    }
    async fn supplied(&self, hop: Hop<'_>) -> Result<Option<wreq::Response>, ErrorCode> {
        self.active()?;
        let value = match self.hook {
            Some(h) => h.run(hop, &self.port, self.limit).await?,
            None => None,
        };
        self.active()?;
        Ok(value)
    }
    async fn authorize(&self, request: &mut Request) -> Result<(), ErrorCode> {
        let Some(key) = request.preflight() else {
            return Ok(());
        };
        if !self.network.permissions.allows(&key) {
            let mut headers = key.headers();
            self.network.apply_defaults(&mut headers);
            let hop = Hop {
                url: &request.url,
                method: "OPTIONS",
                headers: &headers,
                body: &Bytes::new(),
            };
            let response = match self.supplied(hop).await? {
                Some(response) => response,
                None => hop.send(&self.client).await?,
            };
            self.active()?;
            let ttl = key.validate(request, response.status().as_u16(), response.headers())?;
            self.network.permissions.remember(key, ttl);
        }
        request.authorize();
        Ok(())
    }
    async fn run(&self, mut request: Request) -> Result<Vec<u8>, ErrorCode> {
        loop {
            self.active()?;
            self.authorize(&mut request).await?;
            let mut headers = request.headers()?;
            self.network.apply_defaults(&mut headers);
            let hop = Hop {
                url: &request.url,
                method: &request.method,
                headers: &headers,
                body: &request.body,
            };
            let supplied = self.supplied(hop).await?;
            let cache = &self.network.cache;
            // Explicit overrides always win and never populate the transport cache.
            let lookup = if supplied.is_none() {
                cache.lookup(&request, &headers)
            } else {
                None
            };
            if let Some((h, body)) = lookup.as_ref().and_then(|l| l.hit()) {
                self.port.trace("cache_hit");
                request.check_cors(&h)?;
                return encode(&request, 200, &h, &body);
            }
            let conditional = lookup.as_ref().is_some_and(|l| l.conditional(&mut headers));
            let mut response = match supplied {
                Some(r) => r,
                None => {
                    self.port.trace("transport_started");
                    let response = Hop {
                        url: &request.url,
                        method: &request.method,
                        headers: &headers,
                        body: &request.body,
                    }
                    .send(&self.client)
                    .await?;
                    self.port.trace("response_headers_received");
                    response
                }
            };
            self.active()?;
            let received = Instant::now();
            let status = response.status().as_u16();
            if conditional
                && status == 304
                && let Some(l) = lookup
            {
                let (h, body) = l.merge(response.headers())?;
                request.accept(&h)?;
                cache.commit(l, 200, &h, &body, received);
                return encode(&request, 200, &h, &body);
            }
            cache.invalidate(&request, status, response.headers());
            request.accept(response.headers())?;
            if request.redirect(status, response.headers())? {
                continue;
            }
            // Keep a single frame intact. Coalesce only when a second frame arrives.
            let mut first = Bytes::new();
            let mut rest = Vec::new();
            while let Some(frame) = response.frame().await {
                if let Ok(chunk) = frame.map_err(transport_error)?.into_data() {
                    if chunk.len() > self.limit - first.len() - rest.len() {
                        return Err(ErrorCode::Overflow);
                    }
                    if first.is_empty() && rest.is_empty() {
                        first = chunk;
                    } else if !chunk.is_empty() {
                        if !first.is_empty() {
                            rest.reserve(first.len() + chunk.len());
                            rest.extend_from_slice(&first);
                            first = Bytes::new();
                        }
                        rest.extend_from_slice(&chunk);
                    }
                }
            }
            self.port.trace("response_body_received");
            self.active()?;
            let body = if rest.is_empty() {
                first
            } else {
                Bytes::from(rest)
            };
            if let Some(l) = lookup {
                cache.commit(l, status, response.headers(), &body, received);
            }
            return encode(&request, status, response.headers(), &body);
        }
    }
}
fn encode(
    request: &Request,
    status: u16,
    headers: &http::HeaderMap,
    body: &[u8],
) -> Result<Vec<u8>, ErrorCode> {
    // Include length prefixes and header bytes to avoid growing the entire
    // response buffer when appending the body.
    let size = headers.iter().try_fold(
        14 + request.url.as_str().len() + body.len(),
        |n, (key, value)| {
            n.checked_add(8 + key.as_str().len() + value.len())
                .ok_or(ErrorCode::Overflow)
        },
    )?;
    let mut out = Vec::with_capacity(size);
    out.extend_from_slice(b"HPR1");
    out.extend(status.to_le_bytes());
    field(&mut out, request.url.as_str().as_bytes())?;
    let count = u32::try_from(headers.len()).map_err(|_| ErrorCode::Overflow)?;
    out.extend(count.to_le_bytes());
    for (name, value) in headers {
        field(&mut out, name.as_str().as_bytes())?;
        field(&mut out, value.as_bytes())?;
    }
    out.extend_from_slice(body);
    Ok(out)
}
