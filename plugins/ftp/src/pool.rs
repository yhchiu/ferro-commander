//! FTP connections do one thing at a time. Keeping a few lets the user browse
//! while files are being copied.

use crate::{
    connection::{Connection, Settings},
    tls::Tls,
};
use ferro_plugin::vfs::{ErrorKind, Result, VfsError};
use std::{
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

/// Idle connections to keep.
const MAX_IDLE: usize = 4;
/// Servers drop idle connections, so ask before using one after this time.
const CHECK_AFTER: Duration = Duration::from_secs(5);
/// How long to wait for a connection if the server refuses more of them.
const WAIT_FOR_IDLE: Duration = Duration::from_secs(60);

#[derive(Default)]
struct State {
    idle: Vec<(Connection, Instant)>,
    /// Connections taken by an operation or a transfer.
    busy: usize,
}

pub struct Pool {
    settings: Settings,
    tls: Tls,
    state: Mutex<State>,
    returned: Condvar,
}

impl Pool {
    pub fn new(settings: Settings) -> Result<Self> {
        let tls = Tls::new(&settings.trusted_certificate)?;
        Ok(Self {
            settings,
            tls,
            state: Mutex::default(),
            returned: Condvar::new(),
        })
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn take_idle(&self) -> Option<Connection> {
        loop {
            let (mut connection, since) = {
                let mut state = self.lock();
                let idle = state.idle.pop()?;
                state.busy += 1;
                idle
            };
            if since.elapsed() < CHECK_AFTER || connection.is_alive() {
                return Some(connection);
            }
            self.forget();
        }
    }

    /// Takes a connection. It must be given to [`Pool::put_back`] or, if it is
    /// unusable, dropped and reported with [`Pool::forget`].
    pub fn take(&self) -> Result<Connection> {
        if let Some(connection) = self.take_idle() {
            return Ok(connection);
        }
        let error = match Connection::open(&self.settings, &self.tls) {
            Ok(connection) => {
                self.lock().busy += 1;
                return Ok(connection);
            }
            Err(error) => error,
        };
        // Servers limit the connections per user. If we hold some already,
        // share those instead of failing.
        let deadline = Instant::now() + WAIT_FOR_IDLE;
        let is_limit = matches!(
            error.kind,
            ErrorKind::ConnectionFailed | ErrorKind::AuthFailed
        );
        if !is_limit {
            return Err(error);
        }
        loop {
            let state = self.lock();
            if state.busy == 0 && state.idle.is_empty() {
                break;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            let (state, _) = self
                .returned
                .wait_timeout_while(state, left, |state| state.idle.is_empty() && state.busy > 0)
                .unwrap_or_else(PoisonError::into_inner);
            drop(state);
            if let Some(connection) = self.take_idle() {
                return Ok(connection);
            }
        }
        Err(error)
    }

    pub fn put_back(&self, connection: Connection) {
        let mut state = self.lock();
        state.busy -= 1;
        if state.idle.len() < MAX_IDLE {
            state.idle.push((connection, Instant::now()));
        }
        drop(state);
        self.returned.notify_one();
    }

    pub fn forget(&self) {
        self.lock().busy -= 1;
        self.returned.notify_one();
    }

    /// Runs one operation on a connection.
    pub fn with<T>(&self, operation: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        let mut connection = self.take()?;
        let result = operation(&mut connection);
        match &result {
            Err(VfsError {
                kind: ErrorKind::ConnectionFailed | ErrorKind::Timeout,
                ..
            }) => {
                self.forget();
            }
            _ => self.put_back(connection),
        }
        result
    }
}
