use crate::{
    convert::{Item, from_millis, with_marks},
    session::{Repeat, Session, split},
};
use ferro_plugin::vfs::*;
use smb2::{FileAttributes, FileDownload, FileReader, FileTimes, FileWriter, RenameOptions};
use std::{
    io::{self, Read, Write},
    sync::Arc,
};

/// Bytes to ask for at once when reading from the middle of a file.
const BLOCK: u64 = 1 << 20;
/// Whoever begins in the middle of a file often needs no more than this.
const FIRST_BLOCK: u64 = 64 << 10;

/// The shares of a server. The first folder of every path is a share.
pub struct SmbFs {
    session: Arc<Session>,
    home: VPath,
}

impl SmbFs {
    pub fn new(session: Session, home: VPath) -> Result<Self> {
        let fs = Self {
            session: Arc::new(session),
            home,
        };
        if !fs.home.is_root() {
            // Report a mistyped share now, while the user looks at its name.
            fs.stat(&fs.home)?;
        }
        Ok(fs)
    }

    fn list_shares(&self) -> Result<Vec<Entry>> {
        let mut names = self.session.open_shares();
        match self
            .session
            .with_client(async |client| client.list_shares().await)
        {
            Ok(shares) => {
                for share in shares {
                    if !names
                        .iter()
                        .any(|name| name.eq_ignore_ascii_case(&share.name))
                    {
                        names.push(share.name);
                    }
                }
            }
            // Servers may keep the list to themselves and still have shares.
            Err(refusal) if names.is_empty() => return Err(refusal),
            Err(refusal) => log::info!("cannot list shares: {refusal}"),
        }
        Ok(names
            .into_iter()
            .map(|name| Entry {
                // Windows hides administrative shares by this convention.
                hidden: name.ends_with('$'),
                ..Entry::new(name, Kind::Dir)
            })
            .collect())
    }

    /// Deletes with `delete`, removing the read-only attribute if it is in the
    /// way. Asking for confirmation is up to the program, not the server.
    fn delete(&self, path: &VPath, delete: impl Fn() -> Result<()>) -> Result<()> {
        match delete() {
            Err(refusal) if refusal.kind == ErrorKind::ReadOnly => {
                self.session
                    .with_share(path, Repeat::Safe, async |client, tree, path| {
                        let writable = FileTimes::new().set_attributes(FileAttributes(0));
                        client.set_times(tree, path, writable).await
                    })?;
                delete()
            }
            result => result,
        }
    }
}

impl Vfs for SmbFs {
    fn label(&self) -> String {
        let settings = &self.session.settings;
        let user = match settings.user.as_str() {
            "" => String::new(),
            user => format!("{user}@"),
        };
        let port = match settings.port {
            445 => String::new(),
            port => format!(":{port}"),
        };
        format!("smb://{user}{}{port}", settings.host)
    }

    fn home(&self) -> VPath {
        self.home.clone()
    }

    fn caps(&self) -> Caps {
        Caps::WRITE | Caps::RENAME | Caps::SET_MODIFIED | Caps::SPACE | Caps::SET_MARKS
    }

    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        if dir.is_root() {
            return self.list_shares();
        }
        let entries = self
            .session
            .with_share(dir, Repeat::Safe, async |client, tree, path| {
                client.list_directory(tree, path).await
            })?;
        Ok(entries
            .into_iter()
            .filter(|entry| entry.name != "." && entry.name != "..")
            .map(|entry| {
                Entry::from(Item {
                    is_link: entry.is_link(),
                    name: entry.name,
                    size: entry.size,
                    modified: entry.modified,
                    created: entry.created,
                    attributes: entry.attributes,
                    is_directory: entry.is_directory,
                })
            })
            .collect())
    }

    fn stat(&self, path: &VPath) -> Result<Entry> {
        let Some(name) = path.name() else {
            return Ok(Entry {
                hidden: false,
                ..Entry::new("/", Kind::Dir)
            });
        };
        let info = self
            .session
            .with_share(path, Repeat::Safe, async |client, tree, path| {
                client.stat(tree, path).await
            })?;
        Ok(Entry::from(Item {
            name: name.to_owned(),
            size: info.size,
            modified: info.modified,
            created: info.created,
            attributes: info.attributes,
            is_directory: info.is_directory,
            is_link: info.is_link(),
        }))
    }

    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        let source = self
            .session
            .with_share(path, Repeat::Safe, async |client, tree, path| {
                Ok(if offset == 0 {
                    Source::Whole(Box::new(client.open_file_download(tree, path).await?))
                } else {
                    let reader = Box::new(client.open_file_reader(tree, path).await?);
                    Source::Part {
                        reader,
                        offset,
                        size: FIRST_BLOCK,
                    }
                })
            })?;
        Ok(Box::new(Reader {
            session: self.session.clone(),
            source: Some(source),
            block: Vec::new(),
            used: 0,
        }))
    }

    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        let mode = options.mode;
        let writer = self
            .session
            .with_share(path, Repeat::Never, async |client, tree, path| match mode {
                WriteMode::CreateNew => client.create_file_writer_exclusive(tree, path).await,
                WriteMode::Overwrite => client.create_file_writer(tree, path).await,
                WriteMode::Append => {
                    let end = client.stat(tree, path).await?.size;
                    client.create_file_writer_at(tree, path, end).await
                }
            })?;
        Ok(Box::new(Writer {
            session: self.session.clone(),
            writer: Some(writer),
        }))
    }

    fn create_dir(&self, path: &VPath) -> Result<()> {
        self.session
            .with_share(path, Repeat::Never, async |client, tree, path| {
                client.create_directory(tree, path).await
            })
    }

    fn remove_file(&self, path: &VPath) -> Result<()> {
        self.delete(path, || {
            let refusal =
                match self
                    .session
                    .with_share(path, Repeat::Never, async |client, tree, path| {
                        client.delete_file(tree, path).await
                    }) {
                    Ok(()) => return Ok(()),
                    Err(refusal) => refusal,
                };
            let maybe_link = matches!(refusal.kind, ErrorKind::Other | ErrorKind::IsADirectory);
            if !maybe_link || !self.stat(path)?.kind.is_link() {
                return Err(refusal);
            }
            self.session
                .with_share(path, Repeat::Never, async |client, tree, path| {
                    client.delete_link(tree, path).await
                })
        })
    }

    fn remove_dir(&self, path: &VPath) -> Result<()> {
        self.delete(path, || {
            self.session
                .with_share(path, Repeat::Never, async |client, tree, path| {
                    client.delete_directory(tree, path).await
                })
        })
    }

    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        let (from_share, _) = split(from)?;
        let (to_share, target) = split(to)?;
        if !from_share.eq_ignore_ascii_case(to_share) {
            return Err(ErrorKind::CrossDevice.into());
        }
        self.session
            .with_share(from, Repeat::Never, async |client, tree, from| {
                let options = RenameOptions::new().replace_if_exists(overwrite);
                client.rename_with(tree, from, target, options).await
            })
    }

    fn set_meta(&self, path: &VPath, change: &MetaChange) -> Result<()> {
        let mut times = FileTimes::new();
        if let Some(modified) = change.modified {
            times = times.set_modified(from_millis(modified));
        }
        let has_marks = change.readonly.is_some() || change.hidden.is_some();
        if !has_marks && change.modified.is_none() {
            return Ok(());
        }
        self.session
            .with_share(path, Repeat::Safe, async |client, tree, path| {
                let mut times = times;
                if has_marks {
                    // The server only takes all attributes together.
                    let old = client.stat(tree, path).await?.attributes;
                    times = times.set_attributes(with_marks(old, change));
                }
                client.set_times(tree, path, times).await
            })
    }

    fn space(&self, path: &VPath) -> Result<Space> {
        let info = self
            .session
            .with_share(path, Repeat::Safe, async |client, tree, _| {
                client.fs_info(tree).await
            })?;
        Ok(Space {
            total: info.total_bytes,
            free: info.free_bytes,
        })
    }
}

enum Source {
    /// From the beginning, with read-ahead.
    Whole(Box<FileDownload<'static>>),
    Part {
        reader: Box<FileReader>,
        offset: u64,
        /// How much to ask for the next time.
        size: u64,
    },
}

struct Reader {
    session: Arc<Session>,
    /// `None` once everything was read.
    source: Option<Source>,
    block: Vec<u8>,
    /// Bytes of `block` that were handed out.
    used: usize,
}

impl Read for Reader {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        while self.used == self.block.len() {
            let next = match &mut self.source {
                None => return Ok(0),
                Some(Source::Whole(download)) => self
                    .session
                    .wait(async { download.next_chunk().await.transpose() })?,
                Some(Source::Part {
                    reader,
                    offset,
                    size,
                }) => {
                    let block = self.session.wait(reader.read_at(*offset, *size))?;
                    *offset += block.len() as u64;
                    *size = (*size * 2).min(BLOCK);
                    Some(block).filter(|block| !block.is_empty())
                }
            };
            self.used = 0;
            self.block = next.unwrap_or_else(|| {
                self.close();
                Vec::new()
            });
        }
        let len = data.len().min(self.block.len() - self.used);
        data[..len].copy_from_slice(&self.block[self.used..self.used + len]);
        self.used += len;
        Ok(len)
    }
}

impl Reader {
    fn close(&mut self) {
        // Closing a file starts background work, which needs the runtime.
        let _context = self.session.runtime.enter();
        self.source = None;
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.close();
    }
}

struct Writer {
    session: Arc<Session>,
    /// `None` once the file is complete.
    writer: Option<FileWriter>,
}

impl Write for Writer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let writer = self.writer.as_mut().ok_or(io::ErrorKind::BrokenPipe)?;
        self.session.wait(writer.write_chunk(data))?;
        Ok(data.len())
    }

    /// Nothing to do: the data is on its way, and `finish` waits for it.
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl WriteStream for Writer {
    fn finish(mut self: Box<Self>) -> Result<()> {
        if let Some(writer) = self.writer.take() {
            self.session.wait(writer.finish())?;
        }
        Ok(())
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        // Waiting for the end means that the file can be deleted right after.
        if let Some(writer) = self.writer.take()
            && let Err(failure) = self.session.wait(writer.abort())
        {
            log::info!("while abandoning a file: {failure}");
        }
    }
}
