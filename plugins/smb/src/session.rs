//! The connection to a server and the shares opened on it.

use crate::convert::{error, kind};
use ferro_plugin::vfs::{ErrorKind, Result, VPath, VfsError};
use smb2::{ClientConfig, SmbClient, Tree};
use std::{
    collections::HashMap,
    future::Future,
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::runtime::Runtime;

pub struct Settings {
    pub host: String,
    pub port: u16,
    pub domain: String,
    pub user: String,
    pub password: String,
    pub encrypt: bool,
}

/// Whether an operation may run again after the connection broke in the middle.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Repeat {
    /// It changes nothing, or running it twice has the same result.
    Safe,
    /// It may have been carried out although no answer came.
    Never,
}

pub struct Session {
    // Dropped before the runtime, which its background work needs.
    state: Mutex<State>,
    pub runtime: Runtime,
    pub settings: Settings,
}

struct State {
    client: SmbClient,
    /// By name in lower case, because the server ignores case.
    shares: HashMap<String, Tree>,
}

impl Session {
    pub fn connect(settings: Settings) -> Result<Self> {
        // Copies run on threads of their own, which wait here for the network.
        // The library's background work is light.
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("smb")
            .enable_all()
            .build()?;
        let address = if settings.host.contains(':') {
            format!("[{}]:{}", settings.host, settings.port)
        } else {
            format!("{}:{}", settings.host, settings.port)
        };
        let config = |user: &str| ClientConfig {
            addr: address.clone(),
            timeout: Duration::from_secs(15),
            username: user.to_owned(),
            password: settings.password.clone(),
            domain: settings.domain.clone(),
            require_encryption: settings.encrypt,
            ..Default::default()
        };
        let client = runtime.block_on(async {
            match SmbClient::connect(config(&settings.user)).await {
                // Some servers know no nameless guests, only this account.
                Err(refusal)
                    if settings.user.is_empty() && kind(&refusal) == ErrorKind::AuthFailed =>
                {
                    SmbClient::connect(config("Guest")).await
                }
                result => result,
            }
        });
        let state = State {
            client: client.map_err(error)?,
            shares: HashMap::new(),
        };
        Ok(Self {
            state: Mutex::new(state),
            runtime,
            settings,
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs an operation of the server itself.
    pub fn with_client<T>(
        &self,
        operation: impl AsyncFn(&mut SmbClient) -> smb2::Result<T>,
    ) -> Result<T> {
        self.run(Repeat::Safe, async |state| {
            operation(&mut state.client).await
        })
    }

    /// Runs an operation on `path`, given as the share and the path in it.
    pub fn with_share<T>(
        &self,
        path: &VPath,
        repeat: Repeat,
        operation: impl AsyncFn(&mut SmbClient, &mut Tree, &str) -> smb2::Result<T>,
    ) -> Result<T> {
        let (share, inside) = split(path)?;
        self.run(repeat, async |state| {
            let key = share.to_lowercase();
            if !state.shares.contains_key(&key) {
                let tree = state.client.connect_share(share).await?;
                state.shares.insert(key.clone(), tree);
            }
            let tree = state.shares.get_mut(&key).expect("inserted above");
            operation(&mut state.client, tree, inside).await
        })
    }

    /// Runs an operation, and again for a moment if a file is in use.
    ///
    /// A server that is still reading a file does not close it before it is done,
    /// but goes on with other requests. So a file can be in use although we have
    /// closed it. Virus scanners hold files for a moment too. Such a refusal
    /// means that nothing was done.
    fn run<T>(
        &self,
        repeat: Repeat,
        operation: impl AsyncFn(&mut State) -> smb2::Result<T>,
    ) -> Result<T> {
        for pause in [10, 30, 100, 300] {
            match self.run_once(repeat, &operation) {
                Err(refusal) if refusal.kind == ErrorKind::InUse => {
                    std::thread::sleep(Duration::from_millis(pause));
                }
                result => return result,
            }
        }
        self.run_once(repeat, &operation)
    }

    fn run_once<T>(
        &self,
        repeat: Repeat,
        operation: &impl AsyncFn(&mut State) -> smb2::Result<T>,
    ) -> Result<T> {
        let mut state = self.state();
        self.runtime.block_on(async {
            if state.client.is_disconnected() {
                state.reconnect().await?;
            }
            match operation(&mut state).await {
                Err(failure)
                    if repeat == Repeat::Safe && kind(&failure) == ErrorKind::ConnectionFailed =>
                {
                    log::info!("connecting again after: {failure}");
                    state.reconnect().await?;
                    operation(&mut state).await.map_err(error)
                }
                result => result.map_err(error),
            }
        })
    }

    /// Names of the shares that were opened so far.
    pub fn open_shares(&self) -> Vec<String> {
        let state = self.state();
        state
            .shares
            .values()
            .map(|tree| tree.share_name.clone())
            .collect()
    }

    /// Waits for work of the library.
    pub fn wait<T>(&self, work: impl Future<Output = smb2::Result<T>>) -> Result<T> {
        self.runtime.block_on(work).map_err(error)
    }
}

impl State {
    async fn reconnect(&mut self) -> Result<()> {
        self.shares.clear();
        self.client.reconnect().await.map_err(error)
    }
}

/// Splits `/share/folder/file` into `share` and `folder/file`.
pub fn split(path: &VPath) -> Result<(&str, &str)> {
    let inside = path.as_str().trim_start_matches('/');
    match inside.split_once('/') {
        _ if inside.is_empty() => Err(VfsError::new(
            ErrorKind::Unsupported,
            "this only works inside a share",
        )),
        Some(parts) => Ok(parts),
        None => Ok((inside, "")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_start_with_the_share() {
        assert_eq!(split(&VPath::new("/media")).unwrap(), ("media", ""));
        assert_eq!(split(&VPath::new("/media/a/b")).unwrap(), ("media", "a/b"));
        assert_eq!(
            split(&VPath::root()).unwrap_err().kind,
            ErrorKind::Unsupported
        );
    }
}
