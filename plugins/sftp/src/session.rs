//! The connection to a server.

use crate::{
    Settings, convert,
    host_key::{self, Known, Verdict, Watch},
    login::{Login, Secrets},
};
use ferro_plugin::{
    Answer, Nobody, Question, User,
    vfs::{ErrorKind, Result, VfsError},
};
use russh::{
    Disconnect,
    client::{self, Handle},
    kex, mac,
};
use russh_sftp::client::{Config, SftpSession, error::Error as SftpError};
use std::{
    future::Future,
    io,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{net::TcpStream, runtime::Runtime, time::timeout};

/// How long an address may take to answer.
const PATIENCE: Duration = Duration::from_secs(10);

/// Whether an operation may run again after the connection broke in the middle.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Repeat {
    /// It changes nothing, or running it twice has the same result.
    Safe,
    /// It may have been carried out although no answer came.
    Never,
}

pub struct Session {
    pub settings: Settings,
    known: Mutex<Known>,
    secrets: Mutex<Secrets>,
    live: Mutex<Arc<Live>>,
    // Dropped after everything that needs it.
    runtime: Runtime,
}

/// A connection. Files stay open on the one they were opened on.
pub struct Live {
    server: Handle<Watch>,
    pub sftp: Arc<SftpSession>,
}

/// Notices whether the user had to answer something.
struct Listener<'a> {
    user: &'a dyn User,
    was_asked: AtomicBool,
}

impl User for Listener<'_> {
    fn ask(&self, question: &Question) -> Result<Answer> {
        self.was_asked.store(true, Ordering::Relaxed);
        self.user.ask(question)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Session {
    pub fn connect(
        settings: Settings,
        mut known: Known,
        mut secrets: Secrets,
        user: &dyn User,
    ) -> Result<Self> {
        // Copies run on threads of their own, which wait here for the network.
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("sftp")
            .enable_all()
            .build()?;
        let live = runtime.block_on(connect(&settings, &mut known, &mut secrets, user))?;
        Ok(Self {
            settings,
            known: Mutex::new(known),
            secrets: Mutex::new(secrets),
            live: Mutex::new(Arc::new(live)),
            runtime,
        })
    }

    /// The current connection, or a new one if it is not `lost`.
    fn live(&self, lost: Option<&Arc<Live>>) -> Result<Arc<Live>> {
        let mut live = lock(&self.live);
        let is_lost = lost.is_some_and(|lost| Arc::ptr_eq(lost, &live));
        if is_lost || live.server.is_closed() {
            log::info!("connecting again");
            let (mut known, mut secrets) = (lock(&self.known), lock(&self.secrets));
            let new = connect(&self.settings, &mut known, &mut secrets, &Nobody);
            *live = Arc::new(self.runtime.block_on(new)?);
        }
        Ok(live.clone())
    }

    /// Runs an operation, and again if the connection breaks and `repeat` allows it.
    pub fn run<T>(
        &self,
        repeat: Repeat,
        operation: impl AsyncFn(&Arc<Live>) -> Result<T, SftpError>,
    ) -> Result<T> {
        let live = self.live(None)?;
        let result = self.runtime.block_on(operation(&live));
        match result.map_err(convert::sftp_error) {
            Err(failure) if live.is_lost(&failure) => {
                if repeat == Repeat::Never {
                    return Err(VfsError::new(ErrorKind::ConnectionFailed, failure.message));
                }
                let live = self.live(Some(&live))?;
                let result = self.runtime.block_on(operation(&live));
                result.map_err(convert::sftp_error)
            }
            result => result,
        }
    }

    /// Waits for work on a file that is already open.
    pub fn wait<T>(&self, work: impl Future<Output = T>) -> T {
        self.runtime.block_on(work)
    }
}

impl Live {
    fn is_lost(&self, failure: &VfsError) -> bool {
        failure.kind == ErrorKind::ConnectionFailed || self.server.is_closed()
    }

    /// Why reading or writing a file failed.
    pub fn failure(&self, error: io::Error) -> VfsError {
        let inner = error.get_ref();
        let known = inner.and_then(|inner| inner.downcast_ref::<SftpError>());
        let mut failure = match known {
            Some(error) => convert::sftp_error(error.clone()),
            None => VfsError::from(error),
        };
        if self.is_lost(&failure) {
            failure.kind = ErrorKind::ConnectionFailed;
        }
        failure
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // Files that are still open keep the session, so nothing needs it now.
        let live = lock(&self.live).clone();
        let goodbye = live.server.disconnect(Disconnect::ByApplication, "", "");
        let goodbye = async { timeout(Duration::from_secs(1), goodbye).await };
        let _ = self.runtime.block_on(goodbye);
    }
}

/// Connects and logs in, however many attempts the questions on the way take.
async fn connect(
    settings: &Settings,
    known: &mut Known,
    secrets: &mut Secrets,
    user: &dyn User,
) -> Result<Live> {
    let user = Listener {
        user,
        was_asked: AtomicBool::new(false),
    };
    let mut attempts = 0;
    loop {
        attempts += 1;
        let mut server = match greet(settings, known).await? {
            Ok(server) => server,
            // The user can take their time, since nobody waits meanwhile.
            Err(verdict) => {
                let Some((question, key)) = host_key::question(settings, &verdict) else {
                    return Err(ErrorKind::ConnectionFailed.into());
                };
                user.ask(&question).map_err(untrusted)?;
                known.accept(key);
                continue;
            }
        };
        user.was_asked.store(false, Ordering::Relaxed);
        let login = Login {
            server: &mut server,
            settings,
            secrets,
            user: &user,
        };
        let result = login.run().await;
        match result {
            Ok(()) => {
                let sftp = timeout(3 * PATIENCE, start_sftp(&server)).await;
                let sftp = Arc::new(sftp.map_err(|_| ErrorKind::Timeout)??);
                return Ok(Live { server, sftp });
            }
            Err(failure) if failure.kind == ErrorKind::ConnectionFailed && attempts < 5 => {
                // Servers do not wait forever for an answer. Now it is known.
                if user.was_asked.load(Ordering::Relaxed) {
                    continue;
                }
                // They also hang up after some keys they do not know.
                if !std::mem::replace(&mut secrets.skip_keys, true) {
                    continue;
                }
                return Err(failure);
            }
            Err(failure) => return Err(failure),
        }
    }
}

/// Without a question to the user, a key that is not trusted ends the attempt.
fn untrusted(refusal: VfsError) -> VfsError {
    match refusal.kind {
        ErrorKind::Cancelled => VfsError::new(
            ErrorKind::UntrustedCertificate,
            "the key of the server is not the one that was trusted",
        ),
        _ => refusal,
    }
}

/// Connects up to the point where the server has shown its key.
async fn greet(settings: &Settings, known: &Known) -> Result<Result<Handle<Watch>, Verdict>> {
    let mut config = client::Config::default();
    // A broken connection shows within half a minute.
    config.keepalive_interval = Some(Duration::from_secs(10));
    config.keepalive_max = 3;
    // Enough for all requests that are on their way at the same time.
    config.window_size = 8 << 20;
    known.sort(config.preferred.key.to_mut());
    // Old devices know nothing better than these. Whoever does never gets them.
    let old_kex = [
        kex::ECDH_SHA2_NISTP256,
        kex::ECDH_SHA2_NISTP384,
        kex::ECDH_SHA2_NISTP521,
        kex::DH_G14_SHA1,
    ];
    config.preferred.kex.to_mut().extend(old_kex);
    let old_macs = [mac::HMAC_SHA1_ETM, mac::HMAC_SHA1];
    config.preferred.mac.to_mut().extend(old_macs);
    let stream = dial(&settings.host, settings.port).await?;
    let refusal = Arc::new(Mutex::new(None));
    let watch = Watch {
        known: known.clone(),
        refusal: refusal.clone(),
    };
    let greeting = client::connect_stream(Arc::new(config), stream, watch);
    let result = timeout(3 * PATIENCE, greeting).await;
    match result.map_err(|_| ErrorKind::Timeout)? {
        Ok(server) => Ok(Ok(server)),
        Err(error) => match lock(&refusal).take() {
            Some(verdict) => Ok(Err(verdict)),
            None => Err(convert::ssh_error(error)),
        },
    }
}

/// Opens a connection to the first address that answers.
async fn dial(host: &str, port: u16) -> Result<TcpStream> {
    let mut failure = VfsError::new(ErrorKind::ConnectionFailed, "the server has no address");
    let addresses = tokio::net::lookup_host((host, port)).await;
    let addresses =
        addresses.map_err(|error| VfsError::new(ErrorKind::ConnectionFailed, error.to_string()))?;
    for address in addresses {
        match timeout(PATIENCE, TcpStream::connect(address)).await {
            Ok(Ok(stream)) => {
                stream.set_nodelay(true)?;
                return Ok(stream);
            }
            Ok(Err(error)) => failure = error.into(),
            Err(_) => failure = ErrorKind::Timeout.into(),
        }
    }
    Err(failure)
}

async fn start_sftp(server: &Handle<Watch>) -> Result<SftpSession> {
    let channel = server.channel_open_session().await;
    let channel = channel.map_err(convert::ssh_error)?;
    let request = channel.request_subsystem(true, "sftp").await;
    request.map_err(convert::ssh_error)?;
    let config = Config {
        // Disks can sleep. Whether the server is there at all shows earlier.
        request_timeout_secs: 60,
        max_concurrent_reads: 32,
        max_concurrent_writes: 64,
        ..Default::default()
    };
    let session = SftpSession::new_with_config(channel.into_stream(), config).await;
    session.map_err(|error| {
        let message = format!("the server does not offer SFTP: {error}");
        VfsError::new(ErrorKind::Unsupported, message)
    })
}
