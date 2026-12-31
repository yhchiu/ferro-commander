//! What the plugins for HTTP have in common.

use crate::{
    certificates::Certificates,
    proxy::{self, Proxy},
};
use bytes::Bytes;
use ferro_vfs::{ErrorKind, Result, VfsError};
use reqwest::{Client, Method, Request, RequestBuilder, Response, Url, redirect::Policy};
use std::{
    error::Error,
    future::Future,
    io::{self, Read},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{runtime::Runtime, task::JoinHandle, time::timeout};

/// How long an address may take to answer.
const CONNECT: Duration = Duration::from_secs(10);
/// How long a server may think about a request, or pause within an answer.
pub const PATIENCE: Duration = Duration::from_secs(60);
/// After this time, whoever reads can decide whether to go on.
const TURN: Duration = Duration::from_millis(100);

/// A client, and the threads that it works on.
pub struct Http {
    client: Client,
    certificates: Arc<Certificates>,
    proxy: Option<Proxy>,
    /// Always there until this is dropped.
    runtime: Option<Runtime>,
}

impl Http {
    /// `trusted_certificate` is the fingerprint of one that the user has confirmed, and
    /// `proxy` the address of the proxy server. Both may be empty.
    pub fn new(name: &str, trusted_certificate: &str, proxy: &str) -> Result<Self> {
        // Copies run on threads of their own, which wait here for the network.
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name(name)
            .enable_all()
            .build()?;
        let certificates = Certificates::new(trusted_certificate)?;
        let failed = |error: reqwest::Error| VfsError::other(error.to_string());
        // Nothing but the settings of this program counts.
        let mut client = Client::builder().no_proxy();
        let parsed = proxy::parse(proxy)?;
        if parsed.is_some() {
            client = client.proxy(reqwest::Proxy::all(proxy).map_err(failed)?);
        }
        let client = client
            .tls_backend_preconfigured(certificates.config(rustls::DEFAULT_VERSIONS)?)
            .redirect(Policy::none())
            .connect_timeout(CONNECT)
            // Notices when the other side is gone, however long an upload takes.
            .tcp_keepalive(Duration::from_secs(30))
            .tcp_keepalive_interval(Duration::from_secs(10))
            .tcp_keepalive_retries(3)
            .user_agent("Ferro Commander")
            .build()
            .map_err(failed)?;
        Ok(Self {
            client,
            certificates,
            proxy: parsed,
            runtime: Some(runtime),
        })
    }

    pub fn request(&self, method: Method, url: Url) -> RequestBuilder {
        self.client.request(method, url)
    }

    /// Sends a request. Any answer is a success.
    pub async fn send(&self, request: Request, patience: Duration) -> Result<Response> {
        let answer = timeout(patience, self.client.execute(request)).await;
        let answer = answer.map_err(|_| ErrorKind::Timeout)?;
        answer.map_err(|error| self.explain(error))
    }

    /// Reads a short answer.
    pub async fn text(&self, response: Response) -> Result<String> {
        self.text_within(response, PATIENCE).await
    }

    /// Reads an answer that the server may still think about.
    pub async fn text_within(&self, response: Response, patience: Duration) -> Result<String> {
        let text = timeout(patience, response.text()).await;
        let text = text.map_err(|_| ErrorKind::Timeout)?;
        text.map_err(|error| self.explain(error))
    }

    /// Finds the better reason if the first request to a server has failed. The library
    /// does not tell what the proxy server has against it.
    pub fn check_proxy(&self, url: &Url, failure: VfsError) -> VfsError {
        let is_network = matches!(
            failure.kind,
            ErrorKind::ConnectionFailed | ErrorKind::Timeout
        );
        let Some(proxy) = self.proxy.as_ref().filter(|_| is_network) else {
            return failure;
        };
        let port = url.port_or_known_default().unwrap_or(443);
        let host = url.host_str().unwrap_or_default();
        proxy::connect(host, port, Some(proxy))
            .err()
            .unwrap_or(failure)
    }

    pub fn explain(&self, error: reqwest::Error) -> VfsError {
        if let Some(rejection) = self.certificates.take_rejection() {
            return rejection;
        }
        let mut kind = if error.is_timeout() {
            ErrorKind::Timeout
        } else if error.is_connect() || error.is_request() || error.is_body() || error.is_decode() {
            ErrorKind::ConnectionFailed
        } else {
            ErrorKind::Other
        };
        // The last one in the chain tells most.
        let mut cause: &dyn Error = &error;
        while let Some(next) = cause.source() {
            cause = next;
            if let Some(error) = cause.downcast_ref::<VfsError>() {
                kind = error.kind;
            } else if let Some(error) = cause.downcast_ref::<io::Error>()
                && error.kind() == io::ErrorKind::TimedOut
            {
                kind = ErrorKind::Timeout;
            }
        }
        VfsError::new(kind, cause.to_string())
    }

    fn runtime(&self) -> &Runtime {
        self.runtime.as_ref().expect("taken only by drop")
    }

    /// Waits for the network.
    pub fn wait<T>(&self, work: impl Future<Output = T>) -> T {
        self.runtime().block_on(work)
    }

    pub fn spawn<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
    ) -> JoinHandle<T> {
        self.runtime().spawn(work)
    }
}

impl Drop for Http {
    fn drop(&mut self) {
        // Work that goes on may hold the last reference, and cannot wait for itself.
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

/// The contents of a file, as they arrive.
pub struct Reader {
    http: Arc<Http>,
    response: Response,
    block: Bytes,
    /// Bytes that nobody asked for.
    skip: u64,
    /// How many of them came already.
    skipped: u64,
}

impl Reader {
    /// `skip` is how many bytes at the beginning do not matter, for servers that send
    /// more than they were asked for.
    pub fn new(http: Arc<Http>, response: Response, skip: u64) -> Self {
        Self {
            http,
            response,
            block: Bytes::new(),
            skip,
            skipped: 0,
        }
    }

    fn fetch(&mut self) -> Result<bool> {
        let next = async { timeout(PATIENCE, self.response.chunk()).await };
        let next = self.http.wait(next).map_err(|_| ErrorKind::Timeout)?;
        let next = next.map_err(|error| self.http.explain(error))?;
        self.block = next.unwrap_or_default();
        Ok(!self.block.is_empty())
    }
}

impl Read for Reader {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        let start = Instant::now();
        while self.block.is_empty() {
            if self.skipped < self.skip && start.elapsed() > TURN {
                return Err(VfsError::interrupted(self.skipped, self.skip).into());
            }
            if data.is_empty() || !self.fetch()? {
                return Ok(0);
            }
            let left = self.skip - self.skipped;
            let skipped = left.min(self.block.len() as u64);
            drop(self.block.split_to(skipped as usize));
            self.skipped += skipped;
        }
        let len = data.len().min(self.block.len());
        data[..len].copy_from_slice(&self.block.split_to(len));
        Ok(len)
    }
}
