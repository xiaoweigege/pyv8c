//! Per-profile HTTP client and cookie store. All public entry points take plain
//! data; a navigation never borrows an engine, page or Python object.
use crate::cookies::{Jar, same_site};
use crate::{Environment, FetchOptions, FetchResponse, Hook, Request, Response, request::Hooks};
use anyhow::{Context, Result, bail, ensure};
use http::header::{LOCATION, SET_COOKIE};
use http_body_util::BodyExt;
use std::{
    sync::{Arc, Mutex},
    time::Instant,
};
use tokio::{runtime::Runtime, sync::watch};
use url::Url;
use wreq::{Client, redirect::Policy};

#[derive(Clone)]
pub struct Cancel(watch::Sender<bool>);

impl Default for Cancel {
    fn default() -> Self {
        Self::new()
    }
}

impl Cancel {
    pub fn new() -> Self {
        Self(watch::channel(false).0)
    }
    pub fn cancel(&self) {
        self.0.send_replace(true);
    }
    pub fn is_cancelled(&self) -> bool {
        *self.0.borrow()
    }
    async fn cancelled(&self) {
        // subscribe after close is legal; wait_for also checks the current value.
        let _ = self.0.subscribe().wait_for(|&v| v).await;
    }
}

#[derive(Clone, Default)]
pub struct Session(Arc<Profile>);

#[derive(Default)]
struct Profile {
    environment: Environment,
    closed: Cancel,
    jar: Jar,
    hooks: Option<Hooks>,
    io: Mutex<Option<Arc<Transport>>>,
}

struct Transport {
    client: Client,
    runtime: Option<Runtime>,
}

impl Transport {
    fn runtime(&self) -> &Runtime {
        self.runtime.as_ref().expect("live transport")
    }
}

impl Drop for Transport {
    fn drop(&mut self) {
        // A pending operation may release the last transport lease from a
        // worker thread; dropping its runtime synchronously would self-join.
        if tokio::runtime::Handle::try_current().is_ok()
            && let Some(runtime) = self.runtime.take()
        {
            runtime.shutdown_background();
        }
    }
}

impl Session {
    pub fn new() -> Result<Self> {
        Ok(Self::default())
    }

    pub fn with_environment(environment: Environment) -> Result<Self> {
        Self::with_hooks(environment, None, None)
    }

    pub fn with_hooks(
        environment: Environment,
        interceptor: Option<Hook>,
        loader: Option<Hook>,
    ) -> Result<Self> {
        Ok(Self(Arc::new(Profile {
            hooks: Hooks::new(interceptor, loader)?,
            environment,
            closed: Cancel::default(),
            jar: Jar::default(),
            io: Mutex::default(),
        })))
    }
    pub fn close(&self) {
        self.0.closed.cancel();
        if let Some(hooks) = &self.0.hooks {
            hooks.close();
        }
        self.0.io.lock().unwrap_or_else(|e| e.into_inner()).take();
    }

    pub fn cookie(&self, url: &str) -> String {
        Url::parse(url)
            .ok()
            .and_then(|url| self.0.jar.header(&url, true, true))
            .unwrap_or_default()
    }

    fn transport(&self) -> Result<Arc<Transport>> {
        let mut io = self.0.io.lock().unwrap_or_else(|e| e.into_inner());
        ensure!(!self.0.closed.is_cancelled(), "profile closed");
        if let Some(transport) = &*io {
            return Ok(transport.clone());
        }
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("pyv8c-http")
            .enable_all()
            .build()?;
        let client = Client::builder()
            .redirect(Policy::none())
            .no_proxy()
            .build()?;
        let transport = Arc::new(Transport {
            client,
            runtime: Some(runtime),
        });
        *io = Some(transport.clone());
        Ok(transport)
    }

    pub(crate) fn active(&self, cancel: &Cancel, deadline: Instant) -> Result<()> {
        ensure!(!self.0.closed.is_cancelled(), "profile closed");
        ensure!(!cancel.is_cancelled(), "navigation cancelled");
        ensure!(Instant::now() < deadline, "navigation timed out");
        Ok(())
    }

    pub(crate) fn run<T, F>(
        &self,
        cancel: &Cancel,
        deadline: Instant,
        load: impl FnOnce(Client) -> F,
    ) -> Result<T>
    where
        F: Future<Output = Result<T>>,
    {
        self.active(cancel, deadline)?;
        let io = self.transport()?;
        io.runtime()
            .block_on(self.limited(cancel, deadline, load(io.client.clone())))
    }

    async fn limited<T>(
        &self,
        cancel: &Cancel,
        deadline: Instant,
        op: impl Future<Output = Result<T>>,
    ) -> Result<T> {
        self.active(cancel, deadline)?;
        let value = tokio::select! {
            biased;
            _ = self.0.closed.cancelled() => bail!("profile closed"),
            _ = cancel.cancelled() => bail!("navigation cancelled"),
            _ = tokio::time::sleep_until(deadline.into()) => bail!("navigation timed out"),
            result = op => result
        }?;
        self.active(cancel, deadline)?;
        Ok(value)
    }

    /// Host requests and document resources share the same per-hop decisions.
    pub fn request(
        &self,
        request: Request,
        deadline: Instant,
        cancel: &Cancel,
    ) -> Result<Response> {
        self.run(cancel, deadline, |client| {
            self.host_request(client, request)
        })
    }

    pub fn submit(
        &self,
        request: Request,
        deadline: Instant,
        cancel: Cancel,
        reply: impl FnOnce(Result<Response>) + Send + 'static,
    ) -> Result<()> {
        let session = self.clone();
        self.spawn(
            cancel,
            deadline,
            move |client| async move { session.host_request(client, request).await },
            reply,
        )
    }

    /// Deliver only a filtered response to a script. Host requests and
    /// navigations use the same HTTP loop but never borrow a script context.
    pub fn submit_fetch(
        &self,
        request: Request,
        policy: FetchOptions,
        deadline: Instant,
        cancel: Cancel,
        reply: impl FnOnce(Result<FetchResponse>) + Send + 'static,
    ) -> Result<()> {
        let session = self.clone();
        self.spawn(
            cancel,
            deadline,
            move |client| async move {
                let mut remaining = 32 * 1024 * 1024;
                session
                    .fetch(&client, request, None, &mut remaining, Some(policy))
                    .await
            },
            reply,
        )
    }

    pub(crate) fn spawn<T, F>(
        &self,
        cancel: Cancel,
        deadline: Instant,
        load: impl FnOnce(Client) -> F,
        reply: impl FnOnce(Result<T>) + Send + 'static,
    ) -> Result<()>
    where
        T: Send + 'static,
        F: Future<Output = Result<T>> + Send + 'static,
    {
        self.active(&cancel, deadline)?;
        let lease = self.transport()?;
        let handle = lease.runtime().handle().clone();
        let session = self.clone();
        let operation = load(lease.client.clone());
        handle.spawn(async move {
            let result = session.limited(&cancel, deadline, operation).await;
            reply(result);
            drop(lease);
        });
        Ok(())
    }

    async fn host_request(&self, client: Client, request: Request) -> Result<Response> {
        let mut remaining = 32 * 1024 * 1024;
        Ok(self
            .fetch(&client, request, None, &mut remaining, None)
            .await?
            .response)
    }

    pub(crate) async fn get(
        &self,
        client: &Client,
        url: Url,
        document: Option<&Url>,
        remaining: &mut usize,
    ) -> Result<TextResponse> {
        let request = Request {
            url: url.into(),
            method: "GET".into(),
            ..Default::default()
        };
        let response = self
            .fetch(client, request, document, remaining, None)
            .await?
            .response;
        let body = String::from_utf8(response.body)
            .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned());
        Ok(TextResponse {
            url: Url::parse(&response.url)?,
            status: response.status,
            body,
        })
    }

    async fn fetch(
        &self,
        client: &Client,
        mut request: Request,
        document: Option<&Url>,
        remaining: &mut usize,
        mut policy: Option<FetchOptions>,
    ) -> Result<FetchResponse> {
        request.validate()?;
        let mut url = Url::parse(&request.url)?;
        for hop in 0..=20 {
            ensure!(
                matches!(url.scheme(), "http" | "https")
                    && url.username().is_empty()
                    && url.password().is_none(),
                "invalid navigation URL"
            );
            let mut http_url = url.clone();
            http_url.set_fragment(None);
            let mut headers = request.headers.clone();
            for (name, value) in [
                ("user-agent", self.0.environment.user_agent()),
                ("accept-language", self.0.environment.accept_language()),
            ] {
                if !headers.iter().any(|(key, _)| key == name) {
                    headers.push((name.into(), value.into()));
                }
            }
            let (local, credentials) = if let Some(options) = &mut policy {
                options
                    .prepare(
                        client,
                        &http_url,
                        &request,
                        &mut headers,
                        self.0.hooks.as_ref(),
                    )
                    .await?;
                (options.same_site(&url), options.credentials())
            } else {
                (document.is_none_or(|doc| same_site(doc, &url)), true)
            };
            if credentials && let Some(cookie) = self.0.jar.header(&url, local, false) {
                headers.push(("cookie".into(), cookie));
            }
            let mut response = request
                .send(client, http_url.as_str(), headers, self.0.hooks.as_ref())
                .await?;
            let status = response.status().as_u16();
            let headers = response.headers();
            if credentials {
                for value in headers.get_all(SET_COOKIE) {
                    if let Ok(line) = value.to_str() {
                        self.0.jar.store(&url, local, line);
                    }
                }
            }
            if let Some(options) = &policy {
                options.check(headers)?;
            }
            if matches!(status, 301 | 302 | 303 | 307 | 308)
                && let Some(location) = headers.get(LOCATION)
            {
                let mut next = url.join(location.to_str()?)?;
                if next.fragment().is_none() {
                    next.set_fragment(url.fragment());
                }
                if let Some(options) = &mut policy
                    && !options.redirect(&url, &next)?
                {
                    return Ok(FetchResponse::filtered(Some(http_url)));
                }
                request.redirect(status, url.origin() != next.origin());
                url = next;
                continue;
            }
            if policy.as_ref().is_some_and(FetchOptions::opaque) {
                return Ok(FetchResponse::filtered(None));
            }
            let mut bytes = Vec::new();
            while let Some(frame) = response.frame().await {
                if let Ok(chunk) = frame?.into_data() {
                    *remaining = remaining
                        .checked_sub(chunk.len())
                        .context("navigation body limit exceeded")?;
                    bytes.extend_from_slice(&chunk);
                }
            }
            let headers = if let Some(options) = &policy {
                options.filter(response.headers())
            } else {
                response
                    .headers()
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.as_bytes().to_vec()))
                    .collect()
            };
            let http1 = response.version() < http::Version::HTTP_2;
            let response = Response {
                url: if policy.is_some() { http_url } else { url }.into(),
                status,
                headers,
                body: bytes,
            };
            return Ok(FetchResponse::received(
                response,
                policy.as_ref(),
                hop > 0,
                http1,
            ));
        }
        bail!("too many redirects")
    }
}

pub(crate) struct TextResponse {
    pub url: Url,
    pub status: u16,
    pub body: String,
}
