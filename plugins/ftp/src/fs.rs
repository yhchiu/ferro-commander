use crate::{
    connection::{Connection, Settings, error},
    listing::{format_time, parse_list, parse_mlsx, parse_time},
    pool::Pool,
    replace,
};
use ferro_plugin::vfs::*;
use std::{
    io::{self, Read, Write},
    sync::Arc,
};
use suppaftp::{RustlsConnector, Status, TlsConnector, TransferStream};

/// The library does not export the stream type itself.
type DataTransfer = TransferStream<<RustlsConnector as TlsConnector>::Stream>;

/// Links in a listing that are checked for leading to a folder. Each costs a
/// round trip.
const MAX_LINK_CHECKS: usize = 40;

pub struct FtpFs {
    pool: Arc<Pool>,
    label: String,
    home: VPath,
    caps: Caps,
}

impl FtpFs {
    pub fn connect(settings: Settings, start: &str) -> Result<Self> {
        let pool = Pool::new(settings)?;
        let (home, caps, encrypted) = pool.with(|connection| {
            let home = VPath::new(&connection.ftp.pwd().unwrap_or_default());
            let mut caps = Caps::WRITE | Caps::RENAME | Caps::SET_MODE;
            if connection.supports("MFMT") {
                caps |= Caps::SET_MODIFIED;
            }
            Ok((home, caps, connection.encrypted))
        })?;
        let Settings {
            host, port, user, ..
        } = pool.settings();
        let scheme = if encrypted { "ftps" } else { "ftp" };
        let default_port = matches!(port, 21 | 990);
        let port = if default_port {
            String::new()
        } else {
            format!(":{port}")
        };
        let user = if user == "anonymous" {
            String::new()
        } else {
            format!("{user}@")
        };
        Ok(Self {
            label: format!("{scheme}://{user}{host}{port}"),
            home: home.resolve(start),
            caps,
            pool: Arc::new(pool),
        })
    }

    fn exists(&self, path: &VPath) -> Result<bool> {
        match self.stat(path) {
            Ok(_) => Ok(true),
            Err(error) if error.kind == ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Replaces an unspecific refusal by a precise one if the state of `path`
    /// explains it.
    fn explain(&self, refusal: VfsError, path: &VPath, expect_missing: bool) -> VfsError {
        if refusal.kind != ErrorKind::Other {
            return refusal;
        }
        let kind = match (self.exists(path), expect_missing) {
            (Ok(true), true) => ErrorKind::AlreadyExists,
            (Ok(false), false) => ErrorKind::NotFound,
            _ => return refusal,
        };
        VfsError { kind, ..refusal }
    }
}

fn list(connection: &mut Connection, dir: &VPath) -> Result<Vec<Entry>> {
    // Entering the folder first avoids passing its name to LIST, where servers
    // take leading dashes for options and spaces for separators.
    connection.ftp.cwd(dir.as_str()).map_err(|failure| {
        let mut error = error(failure);
        if error.kind == ErrorKind::Other {
            error.kind = ErrorKind::NotFound;
        }
        error
    })?;
    if connection.supports("MLST") || connection.supports("MLSD") {
        let lines = connection.ftp.mlsd(None).map_err(error)?;
        return Ok(lines.iter().filter_map(|line| parse_mlsx(line)).collect());
    }
    let lines = match connection.ftp.list(Some("-a")) {
        Ok(lines) if !lines.is_empty() => lines,
        // The server does not know the option for hidden files.
        _ => connection.ftp.list(None).map_err(error)?,
    };
    let now = jiff::Timestamp::now()
        .to_zoned(jiff::tz::TimeZone::UTC)
        .datetime();
    let mut entries: Vec<Entry> = lines
        .iter()
        .filter_map(|line| parse_list(line, now))
        .collect();
    let links = entries
        .iter_mut()
        .filter(|entry| entry.kind == Kind::LinkToFile);
    for link in links.take(MAX_LINK_CHECKS) {
        if connection.ftp.cwd(dir.child(&link.name).as_str()).is_ok() {
            link.kind = Kind::LinkToDir;
        }
    }
    Ok(entries)
}

fn stat(connection: &mut Connection, path: &VPath) -> Result<Entry> {
    let Some(name) = path.name() else {
        return Ok(Entry {
            hidden: false,
            ..Entry::new("/", Kind::Dir)
        });
    };
    if connection.supports("MLST") {
        let line = connection
            .ftp
            .mlst(Some(path.as_str()))
            .map_err(|failure| {
                let mut error = error(failure);
                if matches!(error.kind, ErrorKind::Other | ErrorKind::PermissionDenied) {
                    error.kind = ErrorKind::NotFound;
                }
                error
            })?;
        return match parse_mlsx(line.trim()) {
            Some(entry) => Ok(Entry {
                name: name.into(),
                ..entry
            }),
            // Some servers call every folder "cdir" here.
            None => Ok(Entry::new(name, Kind::Dir)),
        };
    }
    // Asking for the size is much cheaper than listing a large folder, and only
    // files have one.
    if let Ok(size) = connection.ftp.size(path.as_str()) {
        let time = connection
            .ftp
            .custom_command(format!("MDTM {}", path.as_str()), &[Status::File])
            .ok()
            .and_then(|response| {
                let body = String::from_utf8_lossy(&response.body).into_owned();
                parse_time(body.trim().rsplit(' ').next()?)
            });
        return Ok(Entry {
            size: size as u64,
            modified: time,
            ..Entry::new(name, Kind::File)
        });
    }
    if connection.ftp.cwd(path.as_str()).is_ok() {
        return Ok(Entry::new(name, Kind::Dir));
    }
    let parent = path.parent().unwrap_or_else(VPath::root);
    list(connection, &parent)?
        .into_iter()
        .find(|entry| entry.name == name)
        .ok_or_else(|| VfsError::new(ErrorKind::NotFound, path.to_string()))
}

impl Vfs for FtpFs {
    fn label(&self) -> String {
        self.label.clone()
    }

    fn home(&self) -> VPath {
        self.home.clone()
    }

    fn caps(&self) -> Caps {
        self.caps
    }

    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        self.pool.with(|connection| list(connection, dir))
    }

    fn stat(&self, path: &VPath) -> Result<Entry> {
        self.pool.with(|connection| stat(connection, path))
    }

    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        let transfer = Transfer::open(&self.pool, |connection| {
            let ftp = &mut connection.ftp;
            ftp.resume_transfer(to_offset(offset)?).map_err(error)?;
            ftp.retr_as_stream(path.as_str()).map_err(error)
        });
        Ok(Box::new(
            transfer.map_err(|refusal| self.explain(refusal, path, false))?,
        ))
    }

    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        // The protocol cannot create a file exclusively, so look first.
        if options.mode == WriteMode::CreateNew && self.exists(path)? {
            return Err(VfsError::new(ErrorKind::AlreadyExists, path.to_string()));
        }
        let transfer = Transfer::open(&self.pool, |connection| {
            match options.mode {
                WriteMode::Append => connection.ftp.append_with_stream(path.as_str()),
                _ => connection.ftp.put_with_stream(path.as_str()),
            }
            .map_err(error)
        })?;
        Ok(Box::new(transfer))
    }

    fn create_dir(&self, path: &VPath) -> Result<()> {
        self.pool
            .with(|connection| connection.ftp.mkdir(path.as_str()).map_err(error))
            .map_err(|refusal| self.explain(refusal, path, true))
    }

    fn remove_file(&self, path: &VPath) -> Result<()> {
        self.pool
            .with(|connection| connection.ftp.rm(path.as_str()).map_err(error))
            .map_err(|refusal| self.explain(refusal, path, false))
    }

    fn remove_dir(&self, path: &VPath) -> Result<()> {
        let refusal = match self
            .pool
            .with(|connection| connection.ftp.rmdir(path.as_str()).map_err(error))
        {
            Ok(()) => return Ok(()),
            Err(refusal) => self.explain(refusal, path, false),
        };
        if refusal.kind == ErrorKind::Other && self.list(path).is_ok_and(|e| !e.is_empty()) {
            return Err(VfsError {
                kind: ErrorKind::NotEmpty,
                ..refusal
            });
        }
        Err(refusal)
    }

    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        if from == to {
            return self.stat(from).map(|_| ());
        }
        let existing = match self.stat(to) {
            Ok(entry) => Some(entry),
            Err(error) if error.kind == ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        // Folders are never replaced, because their contents would be lost.
        if existing
            .as_ref()
            .is_some_and(|entry| !overwrite || entry.kind == Kind::Dir)
        {
            return Err(VfsError::new(ErrorKind::AlreadyExists, to.to_string()));
        }
        // Servers disagree on whether renaming replaces the target.
        let refusal = match replace::Server::rename(self, from, to) {
            Ok(()) => return Ok(()),
            Err(refusal) => self.explain(refusal, from, false),
        };
        if existing.is_none()
            || replace::is_connection_lost(&refusal)
            || refusal.kind == ErrorKind::NotFound
        {
            return Err(refusal);
        }
        replace::replace(self, from, to)
    }

    fn set_meta(&self, path: &VPath, change: &MetaChange) -> Result<()> {
        self.pool.with(|connection| {
            if let Some(time) = change.modified.and_then(format_time) {
                if !connection.supports("MFMT") {
                    return Err(ErrorKind::Unsupported.into());
                }
                connection
                    .ftp
                    .custom_command(format!("MFMT {time} {}", path.as_str()), &[Status::File])
                    .map_err(error)?;
            }
            if let Some(mode) = change.mode {
                connection
                    .ftp
                    .site(format!("CHMOD {mode:03o} {}", path.as_str()))
                    .map_err(error)?;
            }
            Ok(())
        })
    }
}

impl replace::Server for FtpFs {
    fn exists(&self, path: &VPath) -> Result<bool> {
        FtpFs::exists(self, path)
    }

    fn rename(&self, from: &VPath, to: &VPath) -> Result<()> {
        self.pool.with(|connection| {
            connection
                .ftp
                .rename(from.as_str(), to.as_str())
                .map_err(error)
        })
    }

    fn remove_file(&self, path: &VPath) -> Result<()> {
        Vfs::remove_file(self, path)
    }
}

fn to_offset(offset: u64) -> Result<usize> {
    usize::try_from(offset)
        .map_err(|_| VfsError::new(ErrorKind::Unsupported, "the file is too large to resume"))
}

/// A running upload or download. It occupies its connection until it is over.
struct Transfer {
    pool: Arc<Pool>,
    /// Both are `None` once the transfer is over.
    connection: Option<Connection>,
    stream: Option<DataTransfer>,
}

impl Transfer {
    fn open(
        pool: &Arc<Pool>,
        start: impl FnOnce(&mut Connection) -> Result<DataTransfer>,
    ) -> Result<Self> {
        let mut connection = pool.take()?;
        match start(&mut connection) {
            Ok(stream) => Ok(Self {
                pool: pool.clone(),
                connection: Some(connection),
                stream: Some(stream),
            }),
            Err(error) => {
                if matches!(error.kind, ErrorKind::ConnectionFailed | ErrorKind::Timeout) {
                    pool.forget();
                } else {
                    pool.put_back(connection);
                }
                Err(error)
            }
        }
    }

    /// Reads the server's verdict and releases the connection.
    fn complete(&mut self) -> Result<()> {
        let (Some(stream), Some(connection)) = (self.stream.take(), self.connection.take()) else {
            return Ok(());
        };
        let result = stream.finish().map_err(error);
        match &result {
            Err(e) if matches!(e.kind, ErrorKind::ConnectionFailed | ErrorKind::Timeout) => {
                self.pool.forget();
            }
            _ => self.pool.put_back(connection),
        }
        result
    }
}

impl Drop for Transfer {
    fn drop(&mut self) {
        if let Some(connection) = self.connection.take() {
            // Abandoned half-way: the connection is in the middle of a transfer.
            connection.kill();
            drop(self.stream.take());
            self.pool.forget();
        }
    }
}

impl Read for Transfer {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        let Some(stream) = &mut self.stream else {
            return Ok(0);
        };
        let done = stream.read(data)?;
        if done == 0 && !data.is_empty() {
            // The end of the data looks the same whether the file is complete or
            // the server gave up. Only its reply tells.
            self.complete()?;
        }
        Ok(done)
    }
}

impl Write for Transfer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        match &mut self.stream {
            Some(stream) => stream.write(data),
            None => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.as_mut().map_or(Ok(()), |stream| stream.flush())
    }
}

impl WriteStream for Transfer {
    fn finish(mut self: Box<Self>) -> Result<()> {
        self.flush()?;
        self.complete()
    }
}
