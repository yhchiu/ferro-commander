use crate::{
    convert,
    session::{Live, Repeat, Session},
};
use ferro_plugin::vfs::*;
use russh_sftp::{
    client::{
        SftpSession,
        error::Error as SftpError,
        fs::{File, Metadata},
    },
    protocol::{OpenFlags, SftpString},
};
use std::{
    io::{self, Read, SeekFrom, Write},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt},
    task::JoinSet,
};

/// Bytes to fetch before handing them out.
const BLOCK: usize = 256 << 10;
/// Whoever begins in the middle of a file often needs no more than this.
const FIRST_BLOCK: usize = 64 << 10;

/// The files of a server.
pub struct SftpFs {
    session: Arc<Session>,
    home: VPath,
    /// Whether the server tells how much room is left, which is an addition of OpenSSH.
    has_space: bool,
}

impl SftpFs {
    /// `start` is the folder to open first. It counts from the user's own folder on
    /// the server, unless it starts with `/`.
    pub fn new(session: Session, start: &str) -> Result<Self> {
        let start = if start.is_empty() { "." } else { start };
        let start = names::encode(start);
        let home = session.run(Repeat::Safe, async |live| {
            let sftp = &live.sftp;
            let path = sftp.canonicalize(&start).await?;
            // Report a mistyped folder now, while the user looks at its name.
            sftp.metadata(path.clone()).await?;
            Ok(path)
        })?;
        let space = session.run(Repeat::Safe, async |live| {
            live.sftp.fs_info(home.clone()).await
        });
        Ok(Self {
            session: Arc::new(session),
            home: VPath::new(&names::decode(home.as_bytes())),
            has_space: matches!(space, Ok(Some(_))),
        })
    }

    fn kind_of(&self, path: &VPath) -> Option<Kind> {
        self.stat(path).ok().map(|entry| entry.kind)
    }

    /// Identifies the volume that holds `path`, if the server tells.
    fn volume(&self, path: &VPath) -> Option<u64> {
        let info = self.session.run(Repeat::Safe, async |live| {
            live.sftp.fs_info(remote(path)).await
        });
        info.ok().flatten().map(|info| info.fs_id)
    }

    /// Whether something else than `from` is called `to`.
    fn is_taken(&self, from: &VPath, to: &VPath) -> bool {
        if self.stat(to).is_err() {
            return false;
        }
        // Some servers find a file by a name in the wrong case, but list the right one.
        let lowercase = |path: &VPath| path.as_str().to_lowercase();
        let folder = to.parent().filter(|_| lowercase(from) == lowercase(to));
        match folder.map(|folder| self.list(&folder)) {
            Some(Ok(entries)) => entries.iter().any(|entry| Some(&*entry.name) == to.name()),
            _ => true,
        }
    }

    /// Finds the reason of a refusal, since most have the same number.
    fn explain(&self, refusal: VfsError, reason: impl FnOnce() -> Option<ErrorKind>) -> VfsError {
        // Files that should be folders are "missing".
        if !matches!(refusal.kind, ErrorKind::Other | ErrorKind::NotFound) {
            return refusal;
        }
        match reason() {
            Some(kind) => VfsError::new(kind, refusal.message),
            None => refusal,
        }
    }

    /// Puts one file in the place of another in several steps. The old one is only
    /// deleted once the new one is there.
    fn replace(
        &self,
        from: &VPath,
        to: &VPath,
        step: impl Fn(&VPath, &VPath) -> Result<()>,
    ) -> Result<()> {
        let time = SystemTime::now().duration_since(UNIX_EPOCH);
        let suffix = time.map_or(0, |time| time.as_nanos());
        let folder = to.parent().ok_or(ErrorKind::InvalidName)?;
        let aside = folder.child(&format!(".{}.{suffix}", to.name().unwrap_or_default()));
        step(to, &aside)?;
        if let Err(refusal) = step(from, to) {
            if let Err(error) = step(&aside, to) {
                log::warn!("{to:?} is now called {aside:?}: {error}");
            }
            return Err(refusal);
        }
        self.remove_file(&aside)
    }
}

/// The path as the server expects it.
fn remote(path: &VPath) -> SftpString {
    names::encode(path.as_str()).into()
}

/// Finds out where a link points.
async fn follow(sftp: &SftpSession, path: SftpString, entry: &mut Entry) -> Result<(), SftpError> {
    let target = sftp.read_link(path.clone()).await?;
    entry.link_target = Some(names::decode(target.as_bytes()));
    // The target may not exist.
    if let Ok(target) = sftp.metadata(path).await {
        let target = convert::entry(String::new(), &target);
        if target.kind == Kind::Dir {
            entry.kind = Kind::LinkToDir;
        }
        entry.size = target.size;
    }
    Ok(())
}

impl Vfs for SftpFs {
    fn label(&self) -> String {
        let settings = &self.session.settings;
        let host = match settings.port {
            22 if settings.host.contains(':') => format!("[{}]", settings.host),
            22 => settings.host.clone(),
            _ => settings.address(),
        };
        format!("sftp://{}@{host}", settings.user)
    }

    fn home(&self) -> VPath {
        self.home.clone()
    }

    fn caps(&self) -> Caps {
        let caps = Caps::WRITE | Caps::RENAME | Caps::SET_MODIFIED | Caps::SET_MODE | Caps::SYMLINK;
        if self.has_space {
            caps | Caps::SPACE
        } else {
            caps
        }
    }

    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        let listed = self.session.run(Repeat::Safe, async |live| {
            let sftp = &live.sftp;
            let mut entries = Vec::new();
            let mut links = JoinSet::new();
            for item in sftp.read_dir(remote(dir)).await? {
                let name = names::decode(item.file_name().as_bytes());
                let mut entry = convert::entry(name, &item.metadata());
                if entry.kind.is_link() {
                    let sftp = sftp.clone();
                    links.spawn(async move {
                        if let Err(error) = follow(&sftp, item.path(), &mut entry).await {
                            log::info!("cannot follow {}: {error}", entry.name);
                        }
                        entry
                    });
                } else {
                    entries.push(entry);
                }
            }
            entries.extend(links.join_all().await);
            Ok(entries)
        });
        listed.map_err(|refusal| {
            self.explain(refusal, || {
                let is_folder = self.kind_of(dir)?.is_dir_like();
                (!is_folder).then_some(ErrorKind::NotADirectory)
            })
        })
    }

    fn stat(&self, path: &VPath) -> Result<Entry> {
        let name = path.name().unwrap_or("/");
        self.session.run(Repeat::Safe, async |live| {
            let sftp = &live.sftp;
            let attributes = sftp.symlink_metadata(remote(path)).await?;
            let mut entry = convert::entry(name.to_owned(), &attributes);
            if entry.kind.is_link() {
                follow(sftp, remote(path), &mut entry).await?;
            }
            Ok(entry)
        })
    }

    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        let (live, file) = self.session.run(Repeat::Safe, async |live| {
            let mut file = live.sftp.open(remote(path)).await?;
            if offset > 0 {
                file.seek(SeekFrom::Start(offset)).await?;
            }
            Ok((live.clone(), file))
        })?;
        Ok(Box::new(Reader {
            session: self.session.clone(),
            live,
            file: Some(file),
            size: if offset > 0 { FIRST_BLOCK } else { BLOCK },
            block: Vec::new(),
            used: 0,
        }))
    }

    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        let flags = OpenFlags::WRITE
            | match options.mode {
                WriteMode::CreateNew => OpenFlags::CREATE | OpenFlags::EXCLUDE,
                WriteMode::Overwrite => OpenFlags::CREATE | OpenFlags::TRUNCATE,
                WriteMode::Append => OpenFlags::empty(),
            };
        let opened = self.session.run(Repeat::Never, async |live| {
            let mut file = live.sftp.open_with_flags(remote(path), flags).await?;
            if options.mode == WriteMode::Append {
                file.seek(SeekFrom::End(0)).await?;
            }
            Ok((live.clone(), file))
        });
        let (live, file) = opened.map_err(|refusal| {
            self.explain(refusal, || {
                let old = self.kind_of(path)?;
                if options.mode == WriteMode::CreateNew {
                    Some(ErrorKind::AlreadyExists)
                } else {
                    old.is_dir_like().then_some(ErrorKind::IsADirectory)
                }
            })
        })?;
        Ok(Box::new(Writer {
            session: self.session.clone(),
            live,
            file: Some(file),
            path: path.clone(),
            has_space: self.has_space,
        }))
    }

    fn create_dir(&self, path: &VPath) -> Result<()> {
        let result = self.session.run(Repeat::Never, async |live| {
            live.sftp.create_dir(remote(path)).await
        });
        result.map_err(|refusal| {
            self.explain(refusal, || {
                self.kind_of(path).map(|_| ErrorKind::AlreadyExists)
            })
        })
    }

    fn remove_file(&self, path: &VPath) -> Result<()> {
        let result = self.session.run(Repeat::Never, async |live| {
            live.sftp.remove_file(remote(path)).await
        });
        result.map_err(|refusal| {
            self.explain(refusal, || {
                (self.kind_of(path)? == Kind::Dir).then_some(ErrorKind::IsADirectory)
            })
        })
    }

    fn remove_dir(&self, path: &VPath) -> Result<()> {
        let result = self.session.run(Repeat::Never, async |live| {
            live.sftp.remove_dir(remote(path)).await
        });
        result.map_err(|refusal| {
            self.explain(refusal, || match self.kind_of(path)? {
                Kind::Dir => {
                    let is_empty = self.list(path).ok()?.is_empty();
                    (!is_empty).then_some(ErrorKind::NotEmpty)
                }
                _ => Some(ErrorKind::NotADirectory),
            })
        })
    }

    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        // Many servers replace files without being asked to.
        if !overwrite && self.is_taken(from, to) {
            return Err(ErrorKind::AlreadyExists.into());
        }
        let step = |from: &VPath, to: &VPath| {
            self.session.run(Repeat::Never, async |live| {
                live.sftp.rename(remote(from), remote(to)).await
            })
        };
        let result = if overwrite {
            let replaced = self.session.run(Repeat::Never, async |live| {
                live.sftp.posix_rename(remote(from), remote(to)).await
            });
            match replaced {
                Ok(true) => Ok(()),
                Ok(false) => step(from, to).or_else(|refusal| match self.kind_of(to) {
                    Some(old) if !old.is_dir_like() => self.replace(from, to, step),
                    _ => Err(refusal),
                }),
                Err(refusal) => Err(refusal),
            }
        } else {
            step(from, to)
        };
        result.map_err(|refusal| {
            self.explain(refusal, || {
                self.kind_of(from)?;
                let folder = to.parent()?;
                let is_elsewhere = match (self.volume(from), self.volume(&folder)) {
                    (Some(from), Some(to)) => from != to,
                    // Nothing else is likely.
                    _ => from.parent().as_ref() != Some(&folder),
                };
                is_elsewhere.then_some(ErrorKind::CrossDevice)
            })
        })
    }

    fn set_meta(&self, path: &VPath, change: &MetaChange) -> Result<()> {
        let mut attributes = Metadata::empty();
        if let Some(modified) = change.modified {
            // The protocol has 32 bits, and always sets both times.
            let seconds = u32::try_from(modified.div_euclid(1000))
                .map_err(|_| VfsError::new(ErrorKind::Unsupported, "SFTP has no such time"))?;
            let now = SystemTime::now().duration_since(UNIX_EPOCH);
            attributes.atime = Some(now.map_or(seconds, |now| now.as_secs() as u32));
            attributes.mtime = Some(seconds);
        }
        attributes.permissions = change.mode.map(|mode| mode & 0o7777);
        self.session.run(Repeat::Safe, async |live| {
            live.sftp
                .set_metadata(remote(path), attributes.clone())
                .await
        })
    }

    fn create_symlink(&self, path: &VPath, target: &str) -> Result<()> {
        let result = self.session.run(Repeat::Never, async |live| {
            let (link, target) = (remote(path), SftpString::from(names::encode(target)));
            // OpenSSH has the two the wrong way round, and all others follow it.
            live.sftp.symlink(target, link).await
        });
        result.map_err(|refusal| {
            self.explain(refusal, || {
                self.kind_of(path).map(|_| ErrorKind::AlreadyExists)
            })
        })
    }

    fn space(&self, path: &VPath) -> Result<Space> {
        let info = self.session.run(Repeat::Safe, async |live| {
            live.sftp.fs_info(remote(path)).await
        })?;
        let info = info.ok_or(ErrorKind::Unsupported)?;
        Ok(Space {
            total: info.blocks.saturating_mul(info.fragment_size),
            free: info.blocks_avail.saturating_mul(info.fragment_size),
        })
    }
}

struct Reader {
    session: Arc<Session>,
    live: Arc<Live>,
    /// `None` only while it is closed.
    file: Option<File>,
    /// How much to ask for the next time.
    size: usize,
    block: Vec<u8>,
    /// Bytes of `block` that were handed out.
    used: usize,
}

impl Read for Reader {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        if self.used == self.block.len()
            && let Some(file) = &mut self.file
        {
            self.used = 0;
            self.block.resize(self.size, 0);
            self.size = (self.size * 2).min(BLOCK);
            let result = self.session.wait(file.read(&mut self.block));
            self.block.truncate(*result.as_ref().unwrap_or(&0));
            result.map_err(|error| self.live.failure(error))?;
        }
        let len = data.len().min(self.block.len() - self.used);
        data[..len].copy_from_slice(&self.block[self.used..self.used + len]);
        self.used += len;
        Ok(len)
    }
}

struct Writer {
    session: Arc<Session>,
    live: Arc<Live>,
    /// `None` once the file is complete.
    file: Option<File>,
    path: VPath,
    has_space: bool,
}

impl Writer {
    /// The protocol has no error for a full disk.
    fn failure(&self, error: io::Error) -> VfsError {
        let mut failure = self.live.failure(error);
        if failure.kind == ErrorKind::Other && self.has_space {
            let path = remote(&self.path);
            let info = self.session.wait(self.live.sftp.fs_info(path));
            // Some blocks can stay free although nothing more fits.
            let is_full = |blocks: u64, size: u64| blocks.saturating_mul(size) < 1 << 20;
            if let Ok(Some(info)) = info
                && is_full(info.blocks_avail, info.fragment_size)
            {
                failure.kind = ErrorKind::NoSpace;
            }
        }
        failure
    }
}

impl Write for Writer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let file = self.file.as_mut().ok_or(io::ErrorKind::BrokenPipe)?;
        let result = self.session.wait(file.write_all(data));
        result.map_err(|error| self.failure(error))?;
        Ok(data.len())
    }

    /// Nothing to do: the data is on its way, and `finish` waits for it.
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl WriteStream for Writer {
    fn finish(mut self: Box<Self>) -> Result<()> {
        if let Some(file) = self.file.take() {
            let result = self.session.wait(file.close());
            result.map_err(|error| self.failure(error))?;
        }
        Ok(())
    }
}
