use crate::{
    convert,
    session::{Repeat, Session},
};
use ferro_plugin::vfs::*;
use russh_sftp::{
    client::{SftpSession, error::Error as SftpError, fs::File},
    protocol::SftpString,
};
use std::{
    io::{self, Read, SeekFrom},
    sync::Arc,
};
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt},
    task::JoinSet,
};

/// Bytes to fetch before handing them out.
const BLOCK: usize = 256 << 10;

/// The files of a server.
pub struct SftpFs {
    session: Arc<Session>,
    home: VPath,
}

impl SftpFs {
    /// `start` is the folder to open first. It counts from the user's own folder on
    /// the server, unless it starts with `/`.
    pub fn new(session: Session, start: &str) -> Result<Self> {
        let start = if start.is_empty() { "." } else { start };
        let start = names::encode(start);
        let home = session.run(Repeat::Safe, async |sftp| {
            let path = sftp.canonicalize(&start).await?;
            // Report a mistyped folder now, while the user looks at its name.
            sftp.metadata(path.clone()).await?;
            Ok(path)
        })?;
        Ok(Self {
            session: Arc::new(session),
            home: VPath::new(&names::decode(home.as_bytes())),
        })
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
        Caps::default()
    }

    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        self.session.run(Repeat::Safe, async |sftp| {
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
        })
    }

    fn stat(&self, path: &VPath) -> Result<Entry> {
        let name = path.name().unwrap_or("/");
        self.session.run(Repeat::Safe, async |sftp| {
            let attributes = sftp.symlink_metadata(remote(path)).await?;
            let mut entry = convert::entry(name.to_owned(), &attributes);
            if entry.kind.is_link() {
                follow(sftp, remote(path), &mut entry).await?;
            }
            Ok(entry)
        })
    }

    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        let file = self.session.run(Repeat::Safe, async |sftp| {
            let mut file = sftp.open(remote(path)).await?;
            if offset > 0 {
                file.seek(SeekFrom::Start(offset)).await?;
            }
            Ok(file)
        })?;
        Ok(Box::new(Reader {
            session: self.session.clone(),
            file,
            block: Vec::new(),
            used: 0,
        }))
    }

    fn open_write(&self, _: &VPath, _: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        Err(ErrorKind::Unsupported.into())
    }

    fn create_dir(&self, _: &VPath) -> Result<()> {
        Err(ErrorKind::Unsupported.into())
    }

    fn remove_file(&self, _: &VPath) -> Result<()> {
        Err(ErrorKind::Unsupported.into())
    }

    fn remove_dir(&self, _: &VPath) -> Result<()> {
        Err(ErrorKind::Unsupported.into())
    }

    fn rename(&self, _: &VPath, _: &VPath, _: bool) -> Result<()> {
        Err(ErrorKind::Unsupported.into())
    }
}

struct Reader {
    session: Arc<Session>,
    file: File,
    block: Vec<u8>,
    /// Bytes of `block` that were handed out.
    used: usize,
}

impl Read for Reader {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        if self.used == self.block.len() {
            self.block.resize(BLOCK, 0);
            let len = self.session.wait(self.file.read(&mut self.block))?;
            self.block.truncate(len);
            self.used = 0;
        }
        let len = data.len().min(self.block.len() - self.used);
        data[..len].copy_from_slice(&self.block[self.used..self.used + len]);
        self.used += len;
        Ok(len)
    }
}
