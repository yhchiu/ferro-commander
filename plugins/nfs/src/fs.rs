use crate::{
    convert::{self, remote},
    exports::Place,
    files::{Reader, Writer},
    session::{Repeat, Session, Tree, Version},
};
use ferro_plugin::vfs::*;
use futures_util::{TryStreamExt, future::join_all};
use nfs_rs::{
    Attr, Nfs3ErrorCode, NfsError, OPEN_READ, OPEN_WRITE, OpenFile, OpenOptions, ReaddirplusEntry,
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};

/// Rights of new items, which the server may narrow down.
const FILE_MODE: u32 = 0o644;
const DIR_MODE: u32 = 0o755;
/// Links that lead to further links, before it is taken for a circle.
const MAX_LINKS: usize = 16;
/// How often a list is asked for that is disturbed every time.
const MAX_LISTS: usize = 8;

/// The files of a server.
pub struct NfsFs {
    session: Arc<Session>,
    home: VPath,
    /// NFS 4 only tells the space of the folder that was mounted. By volume.
    volumes: Mutex<HashMap<u64, VPath>>,
}

/// The attributes of the item itself, not of what it links to.
async fn attributes(tree: &Tree, path: &[u8]) -> Result<Attr, NfsError> {
    let (parent, name) = match path.iter().rposition(|&byte| byte == b'/') {
        Some(slash) => (&path[..slash], &path[slash + 1..]),
        None => (&b""[..], path),
    };
    let handle = if name.is_empty() {
        tree.getfh().await
    } else {
        let parent = tree.lookup_path(parent).await?;
        let found = tree.lookup(parent.fh, name).await?;
        match found.attr {
            Some(attributes) => return Ok(attributes),
            None => found.fh,
        }
    };
    tree.getattr(handle).await
}

/// Begins a list again if items came or went while the server made it.
async fn undisturbed<T>(list: impl AsyncFn() -> Result<T, NfsError>) -> Result<T, NfsError> {
    for _ in 1..MAX_LISTS {
        match list().await {
            Err(error) if convert::is_list_disturbed(&error) => {
                log::info!("the list begins again: {error}");
            }
            result => return result,
        }
    }
    list().await
}

/// Whether a server may mean that there is a link in the path. How they say it differs.
fn is_about_link(refusal: &VfsError) -> bool {
    matches!(refusal.kind, ErrorKind::NotADirectory | ErrorKind::Other)
}

fn taken() -> NfsError {
    NfsError::Nfs3(Nfs3ErrorCode::NFS3ERR_EXIST)
}

/// The size of a file that was opened. Links and folders are no files, but some servers
/// notice only when something is read or written.
async fn size_of(tree: &Tree, file: &OpenFile) -> Result<u64, NfsError> {
    let attributes = tree.getattr(file.object.fh.clone()).await?;
    match attributes.type_ {
        convert::LINK => Err(NfsError::Nfs3(Nfs3ErrorCode::NFS3ERR_INVAL)),
        convert::FOLDER => Err(NfsError::Nfs3(Nfs3ErrorCode::NFS3ERR_ISDIR)),
        _ => Ok(attributes.filesize),
    }
}

impl NfsFs {
    pub fn new(session: Session, home: VPath) -> Self {
        Self {
            session: Arc::new(session),
            home,
            volumes: Mutex::default(),
        }
    }

    /// Where a path leads after following the links in it. The last name stays as it is
    /// unless `completely` is set.
    fn resolve(&self, path: &VPath, completely: bool) -> Result<VPath> {
        // The next name is at the end.
        let split = |path: &str| -> Vec<String> {
            let names = path.rsplit('/').filter(|name| !name.is_empty());
            names.map(str::to_owned).collect()
        };
        let mut rest = split(path.as_str());
        let mut path = VPath::root();
        let mut links = 0;
        while let Some(name) = rest.pop() {
            // `..` counts from where a link has led.
            let next = path.resolve(&name);
            let is_last = rest.is_empty() && !completely;
            if is_last || matches!(self.session.place(&next), Place::Above(_)) {
                path = next;
                continue;
            }
            if self.attributes(&next)?.type_ != convert::LINK {
                path = next;
                continue;
            }
            links += 1;
            if links > MAX_LINKS {
                return Err(VfsError::other("the links lead in a circle"));
            }
            let target = self.target(&next)?;
            if target.starts_with('/') {
                path = VPath::root();
            }
            rest.extend(split(&target));
        }
        Ok(path)
    }

    /// The path itself unless it is a link.
    fn resolve_link(&self, path: &VPath) -> Result<VPath> {
        if self.attributes(path)?.type_ == convert::LINK {
            self.resolve(path, true)
        } else {
            Ok(path.clone())
        }
    }

    /// Runs an operation, and again somewhere else if there is a link in the path, since
    /// servers do not follow them.
    fn run<T>(
        &self,
        path: &VPath,
        completely: bool,
        repeat: Repeat,
        operation: impl AsyncFn(&Tree, &[u8]) -> Result<T, NfsError>,
    ) -> Result<T> {
        let refusal = match self.session.run(path, repeat, &operation) {
            Err(refusal) => refusal,
            result => return result,
        };
        if is_about_link(&refusal)
            && let Ok(target) = self.resolve(path, completely)
            && target != *path
        {
            return self.session.run(&target, repeat, operation);
        }
        Err(refusal)
    }

    /// What a link says, not where it leads in the end.
    fn target(&self, link: &VPath) -> Result<String> {
        let target = self.run(link, false, Repeat::Safe, async |tree, path| {
            tree.readlink_path(path).await
        });
        target.map(|target| names::decode(&target))
    }

    fn attributes(&self, path: &VPath) -> Result<Attr> {
        self.run(path, false, Repeat::Safe, async |tree, path| {
            attributes(tree, path).await
        })
    }

    /// Finds out where a link leads.
    fn follow(&self, path: &VPath, entry: &mut Entry) -> Result<()> {
        entry.link_target = Some(self.target(path)?);
        // The target may not exist.
        if let Ok(target) = self.resolve(path, true)
            && let Ok(attributes) = self.attributes(&target)
        {
            let target = convert::entry(String::new(), &attributes);
            if target.kind == Kind::Dir {
                entry.kind = Kind::LinkToDir;
            }
            entry.size = target.size;
        }
        Ok(())
    }

    fn rename_exactly(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        let export = |path| match self.session.place(path) {
            Place::Inside { export, .. } => Some(export.clone()),
            _ => None,
        };
        let new = match self.session.place(to) {
            Place::Inside { rest, .. } => remote(rest),
            _ => return Err(ErrorKind::ReadOnly.into()),
        };
        if export(from) != export(to) {
            return Err(ErrorKind::CrossDevice.into());
        }
        // The protocol always replaces. If only the case of a name changes, some servers
        // find the same file again.
        if !overwrite && let Ok(old) = self.attributes(to) {
            let source = self.attributes(from)?;
            if (source.fsid, source.fileid) != (old.fsid, old.fileid) {
                return Err(ErrorKind::AlreadyExists.into());
            }
        }
        self.session.run(from, Repeat::Never, async |tree, old| {
            tree.rename_path(old, &new).await
        })
    }

    /// The highest folder of a volume, which stays longer than those below it.
    fn top_of(&self, mut folder: VPath, volume: u64) -> VPath {
        while let Some(parent) = folder.parent()
            && self
                .attributes(&parent)
                .is_ok_and(|above| above.fsid == volume)
        {
            folder = parent;
        }
        let mut volumes = self.volumes.lock().unwrap_or_else(PoisonError::into_inner);
        volumes.insert(volume, folder.clone());
        folder
    }

    /// Reports items that are of the wrong kind. NFS 4 has one request for deleting
    /// all of them.
    fn check(&self, path: &VPath, is_right: fn(&Kind) -> bool, wrong: ErrorKind) -> Result<()> {
        let kind = convert::entry(String::new(), &self.attributes(path)?).kind;
        if is_right(&kind) {
            Ok(())
        } else {
            Err(wrong.into())
        }
    }
}

impl Vfs for NfsFs {
    fn label(&self) -> String {
        let settings = &self.session.settings;
        let host = &settings.host;
        let host = if host.contains(':') {
            format!("[{host}]")
        } else {
            host.clone()
        };
        match settings.port {
            Some(port) => format!("nfs://{host}:{port}"),
            None => format!("nfs://{host}"),
        }
    }

    fn home(&self) -> VPath {
        self.home.clone()
    }

    fn caps(&self) -> Caps {
        Caps::WRITE
            | Caps::RENAME
            | Caps::SET_MODIFIED
            | Caps::SET_MODE
            | Caps::SYMLINK
            | Caps::SPACE
    }

    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        if let Place::Above(names) = self.session.place(dir) {
            return Ok(names
                .into_iter()
                .map(|name| Entry::new(name, Kind::Dir))
                .collect());
        }
        let items = self.run(dir, true, Repeat::Safe, async |tree, path| {
            let folder = tree.lookup_path(path).await?;
            let items: Vec<ReaddirplusEntry> = undisturbed(async || {
                let stream = tree.readdirplus(folder.fh.clone()).await;
                stream.try_collect().await
            })
            .await?;
            let items = items
                .into_iter()
                .filter(|item| !matches!(&*item.file_name, b"." | b".."));
            // Servers may leave out what costs them too much.
            let complete = items.map(async |item| {
                let attributes = match item.attr {
                    Some(attributes) => Some(attributes),
                    None => match tree.lookup(folder.fh.clone(), &item.file_name).await {
                        Ok(found) if found.attr.is_some() => found.attr,
                        Ok(found) => tree.getattr(found.fh).await.ok(),
                        // It went away meanwhile.
                        Err(error) if error.is_not_found() => return None,
                        Err(_) => None,
                    },
                };
                Some((item.file_name, attributes))
            });
            Ok(join_all(complete).await)
        })?;
        let entries = items.into_iter().flatten().map(|(name, attributes)| {
            let name = names::decode(&name);
            let Some(attributes) = attributes else {
                return Entry::new(name, Kind::Other);
            };
            let mut entry = convert::entry(name, &attributes);
            if entry.kind.is_link()
                && let Err(error) = self.follow(&dir.child(&entry.name), &mut entry)
            {
                log::info!("cannot follow {}: {error}", entry.name);
            }
            entry
        });
        Ok(entries.collect())
    }

    fn stat(&self, path: &VPath) -> Result<Entry> {
        let name = path.name().unwrap_or("/").to_owned();
        if let Place::Above(_) = self.session.place(path) {
            return Ok(Entry::new(name, Kind::Dir));
        }
        let mut entry = convert::entry(name, &self.attributes(path)?);
        if entry.kind.is_link() {
            self.follow(path, &mut entry)?;
        }
        Ok(entry)
    }

    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        let (tree, file) = self.run(path, true, Repeat::Safe, async |tree, path| {
            let file = tree.open_path_stateful(path, OPEN_READ).await?;
            size_of(tree, &file).await?;
            Ok((tree.clone(), file))
        })?;
        let session = self.session.clone();
        Ok(Box::new(Reader::new(session, tree, file, offset)))
    }

    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        let (is_new, is_kept) = match options.mode {
            WriteMode::CreateNew => (true, true),
            WriteMode::Overwrite => (false, false),
            WriteMode::Append => (false, true),
        };
        let opened = self.run(path, !is_new, Repeat::Never, async |tree, path| {
            // The library opens what exists instead of refusing it.
            if is_new && attributes(tree, path).await.is_ok() {
                return Err(taken());
            }
            let options = OpenOptions {
                access: OPEN_WRITE,
                create_mode: (options.mode != WriteMode::Append).then_some(FILE_MODE),
                truncate: !is_kept,
            };
            let file = tree.open_path_with_options(path, options).await?;
            let size = size_of(tree, &file).await?;
            if is_new && size > 0 {
                // Somebody was faster.
                let _ = tree.close_stateful(file).await;
                return Err(taken());
            }
            Ok((tree.clone(), file, size))
        });
        let (tree, file, offset) = opened.map_err(|refusal| {
            // Servers have no common word for this.
            if refusal.kind == ErrorKind::Other
                && self.stat(path).is_ok_and(|item| item.kind.is_dir_like())
            {
                return VfsError::new(ErrorKind::IsADirectory, refusal.message);
            }
            refusal
        })?;
        let session = self.session.clone();
        Ok(Box::new(Writer::new(session, tree, file, offset)))
    }

    fn create_dir(&self, path: &VPath) -> Result<()> {
        self.run(path, false, Repeat::Never, async |tree, path| {
            tree.mkdir_path(path, DIR_MODE).await.map(drop)
        })
    }

    fn remove_file(&self, path: &VPath) -> Result<()> {
        self.check(path, |kind| *kind != Kind::Dir, ErrorKind::IsADirectory)?;
        self.run(path, false, Repeat::Never, async |tree, path| {
            tree.remove_path(path).await
        })
    }

    fn remove_dir(&self, path: &VPath) -> Result<()> {
        self.check(path, |kind| *kind == Kind::Dir, ErrorKind::NotADirectory)?;
        self.run(path, false, Repeat::Never, async |tree, path| {
            tree.rmdir_path(path).await
        })
    }

    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        let result = self.rename_exactly(from, to, overwrite);
        // Servers do not follow links to the folders.
        if let Err(refusal) = &result
            && is_about_link(refusal)
            && let (Ok(old), Ok(new)) = (self.resolve(from, false), self.resolve(to, false))
            && (&old, &new) != (from, to)
        {
            return self.rename_exactly(&old, &new, overwrite);
        }
        result
    }

    fn set_meta(&self, path: &VPath, change: &MetaChange) -> Result<()> {
        let modified = match change.modified {
            None => None,
            Some(time) => Some(
                convert::time(time)
                    .ok_or_else(|| VfsError::new(ErrorKind::Unsupported, "NFS has no such time"))?,
            ),
        };
        let mode = change.mode.map(|mode| mode & 0o7777);
        // Links have such values of their own, which nobody ever sees.
        let path = &self.resolve_link(path)?;
        self.session.run(path, Repeat::Safe, async |tree, path| {
            tree.setattr_path(path, false, mode, None, None, None, None, modified)
                .await
        })
    }

    fn create_symlink(&self, path: &VPath, target: &str) -> Result<()> {
        let target = remote(target);
        self.run(path, false, Repeat::Never, async |tree, path| {
            tree.symlink_path(&target, path).await.map(drop)
        })
    }

    fn space(&self, path: &VPath) -> Result<Space> {
        let mut folder = match self.session.place(path) {
            Place::Inside { export, .. } => export.clone(),
            // These folders are on no disk.
            _ => return Err(ErrorKind::Unsupported.into()),
        };
        // With version 3, each export is mounted on its own anyway.
        if self.session.version != Version::V3 {
            let volume = self.attributes(path)?.fsid;
            let known = || {
                let volumes = self.volumes.lock().unwrap_or_else(PoisonError::into_inner);
                volumes.get(&volume).cloned()
            };
            folder = match known() {
                Some(top) => top,
                None => self.top_of(path.clone(), volume),
            };
        }
        let tree = self.session.tree(&folder)?;
        let info = self.session.wait(tree.fsstat());
        let info = info.map_err(|error| {
            let failure = self.session.explain(error);
            if failure.kind == ErrorKind::ConnectionFailed {
                self.session.forget(&tree);
            }
            failure
        })?;
        if info.tbytes == 0 {
            // A folder above the exports.
            return Err(ErrorKind::Unsupported.into());
        }
        Ok(Space {
            total: info.tbytes,
            free: info.abytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nfs_rs::Nfs4ErrorCode;
    use std::cell::RefCell;

    /// Asks for a list that ends with `failures`, one after the other, and is complete then.
    /// Tells how many of them are left as well.
    fn list(failures: Vec<NfsError>) -> (Result<&'static str, NfsError>, usize) {
        let failures = RefCell::new(failures);
        let runtime = tokio::runtime::Builder::new_current_thread().build();
        let list = undisturbed(async || match failures.borrow_mut().pop() {
            Some(failure) => Err(failure),
            None => Ok("complete"),
        });
        let result = runtime.unwrap().block_on(list);
        (result, failures.into_inner().len())
    }

    #[test]
    fn disturbed_lists_begin_again() {
        let disturbances = vec![
            NfsError::Nfs3(Nfs3ErrorCode::NFS3ERR_NOENT),
            NfsError::Nfs3(Nfs3ErrorCode::NFS3ERR_BAD_COOKIE),
            NfsError::Nfs4(Nfs4ErrorCode::NFS4ERR_NOENT),
            NfsError::Nfs4(Nfs4ErrorCode::NFS4ERR_NOT_SAME),
            NfsError::Xdr("READDIR page made no progress or repeated a cookie".into()),
        ];
        let (result, left) = list(disturbances);
        assert_eq!((result.unwrap(), left), ("complete", 0));

        // Not for ever, and the reason is still the one of the server.
        let missing = || NfsError::Nfs4(Nfs4ErrorCode::NFS4ERR_NOENT);
        let (result, left) = list((0..20).map(|_| missing()).collect());
        assert!(result.unwrap_err().is_not_found());
        assert_eq!(left, 20 - MAX_LISTS);
    }

    #[test]
    fn refused_lists_do_not_begin_again() {
        let refusal = || NfsError::Nfs4(Nfs4ErrorCode::NFS4ERR_ACCESS);
        let (result, left) = list(vec![refusal(), refusal()]);
        let kind = convert::nfs_error(result.unwrap_err()).kind;
        assert_eq!((kind, left), (ErrorKind::PermissionDenied, 1));
    }
}
