//! The connections to a server.

use crate::{
    convert,
    exports::{Exports, Place},
};
use async_trait::async_trait;
use ferro_plugin::vfs::{ErrorKind, Result, VPath, VfsError, names};
use nfs_rs::{BoxedRpcStream, Dialer, Endpoint, Mount, MountOptions, NfsError, TcpDialer};
use std::{
    collections::HashMap,
    fmt::Write,
    future::Future,
    io,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{runtime::Runtime, time::timeout};

/// Whether an operation may run again after the connection broke in the middle.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Repeat {
    /// It changes nothing, or running it twice has the same result.
    Safe,
    /// It may have been carried out although no answer came.
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Version {
    V3,
    V40,
    V41,
}

pub struct Settings {
    pub host: String,
    /// `None` asks the server, or takes the usual one.
    pub port: Option<u16>,
    pub mount_port: Option<u16>,
    pub user: u32,
    pub group: u32,
}

impl Settings {
    /// The address of a folder as the library wants it.
    fn url(&self, version: Version, folder: &VPath) -> String {
        let mut url = String::from("nfs://");
        if self.host.contains(':') {
            let _ = write!(url, "[{}]", self.host);
        } else {
            url += &self.host;
        }
        for byte in names::encode(folder.as_str()) {
            if byte.is_ascii_alphanumeric() || b"/-_".contains(&byte) {
                url.push(byte.into());
            } else {
                let _ = write!(url, "%{byte:02X}");
            }
        }
        let version = match version {
            Version::V3 => "3",
            Version::V40 => "4.0",
            Version::V41 => "4.1",
        };
        let _ = write!(
            url,
            "?version={version}&uid={}&gid={}",
            self.user, self.group
        );
        for (key, port) in [("nfsport", self.port), ("mountport", self.mount_port)] {
            if let Some(port) = port {
                let _ = write!(url, "&{key}={port}");
            }
        }
        url
    }
}

/// Opens connections from the low ports that many servers insist on, as long as the
/// system allows it.
#[derive(Default)]
struct LowPorts {
    are_forbidden: AtomicBool,
    /// Why the last connection was not made. The library does not always tell.
    failure: Mutex<Option<VfsError>>,
}

impl LowPorts {
    async fn connect(&self, endpoint: &Endpoint) -> io::Result<BoxedRpcStream> {
        if !self.are_forbidden.load(Ordering::Relaxed) {
            match TcpDialer::new(false).dial(endpoint).await {
                Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                    log::info!("low ports cannot be used");
                    self.are_forbidden.store(true, Ordering::Relaxed);
                }
                result => return result,
            }
        }
        TcpDialer::new(true).dial(endpoint).await
    }
}

#[async_trait]
impl Dialer for LowPorts {
    async fn resolve(&self, host: &str, port: u16) -> io::Result<Vec<Endpoint>> {
        TcpDialer::default().resolve(host, port).await
    }

    async fn dial(&self, endpoint: &Endpoint) -> io::Result<BoxedRpcStream> {
        let result = self.connect(endpoint).await;
        let failure = result.as_ref().err().map(|error| {
            let error = io::Error::new(error.kind(), error.to_string());
            VfsError::from(error)
        });
        *lock(&self.failure) = failure;
        result
    }
}

pub type Tree = Arc<dyn Mount>;

pub struct Session {
    pub settings: Settings,
    pub version: Version,
    exports: Exports,
    dialer: Arc<LowPorts>,
    mounts: Mutex<HashMap<VPath, Tree>>,
    // Dropped after everything that needs it.
    runtime: Runtime,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Session {
    /// Tries the versions in turn, until one can open the folder `start`.
    pub fn connect(settings: Settings, versions: &[Version], start: &VPath) -> Result<Self> {
        // Copies run on threads of their own, which wait here for the network.
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("nfs")
            .enable_all()
            .build()?;
        let mut session = Self {
            settings,
            version: versions[0],
            exports: Exports::everything(),
            dialer: Arc::default(),
            mounts: Mutex::default(),
            runtime,
        };
        let mut failure: Option<VfsError> = None;
        for &version in versions {
            session.version = version;
            let Err(error) = session.open(start) else {
                return Ok(session);
            };
            log::info!("{version:?} failed: {error}");
            // Not to have a version is less interesting than to refuse something.
            let is_answer = |error: &VfsError| {
                !matches!(
                    error.kind,
                    ErrorKind::ConnectionFailed | ErrorKind::Unsupported | ErrorKind::Timeout
                )
            };
            let is_refusal = |error: &VfsError| error.kind == ErrorKind::PermissionDenied;
            let is_better = failure.as_ref().is_none_or(|failure| {
                (is_answer(&error) && !is_answer(failure))
                    || (is_refusal(&error) && !is_refusal(failure))
            });
            if is_better {
                failure = Some(error);
            }
        }
        Err(failure.unwrap_or_else(|| ErrorKind::Unsupported.into()))
    }

    fn open(&mut self, start: &VPath) -> Result<()> {
        let mut is_unknown = false;
        self.exports = if self.version == Version::V3 {
            let url = self.settings.url(self.version, &VPath::root());
            let listed = nfs_rs::list_exports_with(&url, self.dialer.clone());
            let listed = match self.runtime.block_on(listed) {
                Ok(listed) => listed,
                // Some servers keep the list to themselves.
                Err(error) if !start.is_root() => {
                    log::info!("no list of exports: {error}");
                    Vec::new()
                }
                Err(error) => return Err(self.explain(error)),
            };
            let paths = listed.iter().map(|export| names::decode(&export.path));
            let paths: Vec<_> = paths.map(|path| VPath::new(&path)).collect();
            is_unknown = !paths.is_empty() && !Exports::have(&paths, start);
            Exports::listed(paths, start)
        } else {
            Exports::everything()
        };
        self.run(start, Repeat::Safe, async |tree, rest| {
            tree.resolve_path(rest).await
        })
        .and_then(|found| convert::found(found).map(drop))
        .or_else(|failure| match self.place(start) {
            Place::Above(_) => Ok(()),
            // Servers also refuse what does not exist.
            _ if is_unknown && failure.kind == ErrorKind::PermissionDenied => {
                Err(VfsError::new(ErrorKind::NotFound, failure.message))
            }
            _ => Err(failure),
        })
    }

    pub fn place<'a>(&'a self, path: &'a VPath) -> Place<'a> {
        self.exports.find(path)
    }

    /// The tree that starts at `folder`, which is mounted the first time.
    pub fn tree(&self, folder: &VPath) -> Result<Tree> {
        if let Some(tree) = lock(&self.mounts).get(folder) {
            return Ok(tree.clone());
        }
        let options = MountOptions::from_url(&self.settings.url(self.version, folder));
        let options = options.map_err(convert::nfs_error)?;
        let mount = nfs_rs::mount_with(options, self.dialer.clone());
        let tree: Tree = self
            .runtime
            .block_on(mount)
            .map_err(|error| self.explain(error))?
            .into();
        // Another thread may have been faster.
        let mut mounts = lock(&self.mounts);
        Ok(mounts.entry(folder.clone()).or_insert(tree).clone())
    }

    /// Runs an operation in the export with `path`. It gets the rest of the path.
    pub fn run<T>(
        &self,
        path: &VPath,
        repeat: Repeat,
        operation: impl AsyncFn(&Tree, &[u8]) -> Result<T, NfsError>,
    ) -> Result<T> {
        let (export, rest) = match self.place(path) {
            Place::Inside { export, rest } => (export, names::encode(rest)),
            // These folders exist only here.
            Place::Above(_) => return Err(ErrorKind::ReadOnly.into()),
            Place::Nowhere => {
                let is_new = repeat == Repeat::Never
                    && path
                        .parent()
                        .is_some_and(|parent| matches!(self.place(&parent), Place::Above(_)));
                let kind = if is_new {
                    ErrorKind::ReadOnly
                } else {
                    ErrorKind::NotFound
                };
                return Err(kind.into());
            }
        };
        let mut can_repeat = repeat == Repeat::Safe;
        loop {
            let tree = self.tree(export)?;
            let failure = match self.runtime.block_on(operation(&tree, &rest)) {
                Ok(result) => return Ok(result),
                Err(error) => self.explain(error),
            };
            if failure.kind != ErrorKind::ConnectionFailed {
                return Err(failure);
            }
            self.forget(&tree);
            if !can_repeat {
                return Err(failure);
            }
            can_repeat = false;
        }
    }

    /// Does not use a broken connection again.
    pub fn forget(&self, broken: &Tree) {
        lock(&self.mounts).retain(|_, tree| !Arc::ptr_eq(tree, broken));
    }

    /// Waits for work on a file that is already open.
    pub fn wait<T>(&self, work: impl Future<Output = T>) -> T {
        self.runtime.block_on(work)
    }

    pub fn explain(&self, error: NfsError) -> VfsError {
        let is_about_ports = convert::is_refusal_of_client(&error)
            && self.dialer.are_forbidden.load(Ordering::Relaxed);
        let is_vague = matches!(error, NfsError::Rpc(_)) && !is_about_ports;
        if is_vague && let Some(failure) = lock(&self.dialer.failure).take() {
            return failure;
        }
        let mut failure = convert::nfs_error(error);
        if is_about_ports {
            failure.kind = ErrorKind::PermissionDenied;
            failure.message += ". The server may accept only ports below 1024, which need \
                administrator rights on this system. The option \"insecure\" of the export \
                allows all others";
        }
        failure
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // Files that are still open keep the session, so nothing needs them now.
        let mounts = std::mem::take(&mut *lock(&self.mounts));
        self.runtime.block_on(async {
            let goodbye = mounts.values().map(|tree| tree.umount());
            let goodbye = futures_util::future::join_all(goodbye);
            let _ = timeout(Duration::from_secs(1), goodbye).await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_complete() {
        let mut settings = Settings {
            host: "nas.example".into(),
            port: None,
            mount_port: None,
            user: 1000,
            group: 100,
        };
        let folder = VPath::new("/a b/100%/中");
        assert_eq!(
            settings.url(Version::V41, &folder),
            "nfs://nas.example/a%20b/100%25/%E4%B8%AD?version=4.1&uid=1000&gid=100"
        );
        settings.host = "2001:db8::1".into();
        settings.port = Some(2050);
        settings.mount_port = Some(635);
        assert_eq!(
            settings.url(Version::V3, &VPath::root()),
            "nfs://[2001:db8::1]/?version=3&uid=1000&gid=100&nfsport=2050&mountport=635"
        );
    }
}
