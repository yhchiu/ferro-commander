//! Presents sessions of the other side of the ABI as ordinary [`Vfs`] objects.

use crate::{
    Info, Keeper, OpenRequest, Request,
    abi::{Buffer, PluginTable, Slice},
    ffi::{check, take_result, to_json},
};
use ferro_vfs::*;
use serde::de::DeserializeOwned;
use std::{
    ffi::c_void,
    io::{self, Read, Write},
    path::PathBuf,
    sync::Arc,
};

/// A handle from [`crate::serve::open_session`] of the other side, or from a plugin
/// in another language. Dropping this disconnects it.
pub struct Session {
    table: PluginTable,
    handle: *mut c_void,
    /// The other side has a pointer to it, until the session is disconnected.
    _keeper: Option<Box<Arc<dyn Keeper>>>,
}

// SAFETY: the ABI requires sessions to be usable from several threads at once.
unsafe impl Send for Session {}
// SAFETY: as above.
unsafe impl Sync for Session {}

impl Session {
    /// # Safety
    /// `handle` must be a session of the plugin or host that `table` is from, and
    /// nobody else may disconnect it.
    pub unsafe fn new(table: PluginTable, handle: *mut c_void) -> Self {
        Self {
            table,
            handle,
            _keeper: None,
        }
    }

    /// Lets something live as long as the session.
    #[cfg(any(feature = "host", test))]
    pub fn with_keeper(mut self, keeper: Option<Box<Arc<dyn Keeper>>>) -> Self {
        self._keeper = keeper;
        self
    }

    fn call<T: DeserializeOwned>(&self, request: &Request) -> Result<T> {
        let json = to_json(request)?;
        let mut result = Buffer::EMPTY;
        // SAFETY: the session is open and all pointers are valid for the call.
        let status = unsafe { (self.table.call)(self.handle, Slice::new(&json), &mut result) };
        take_result(self.table.free, status, result)
    }

    fn open(self: &Arc<Self>, request: &OpenRequest) -> Result<PluginStream> {
        let json = to_json(request)?;
        let (mut stream, mut error) = (std::ptr::null_mut(), Buffer::EMPTY);
        // SAFETY: as in `call`.
        let status =
            unsafe { (self.table.open)(self.handle, Slice::new(&json), &mut stream, &mut error) };
        check(self.table.free, status, error)?;
        Ok(PluginStream {
            session: self.clone(),
            handle: stream,
        })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: streams keep the session alive, so none is open any more.
        unsafe { (self.table.disconnect)(self.handle) };
    }
}

struct PluginStream {
    session: Arc<Session>,
    /// Null once closed.
    handle: *mut c_void,
}

// SAFETY: the ABI requires streams to be usable from any one thread at a time.
unsafe impl Send for PluginStream {}

impl PluginStream {
    fn close(&mut self, commit: bool) -> Result<()> {
        let handle = std::mem::replace(&mut self.handle, std::ptr::null_mut());
        if handle.is_null() {
            return Ok(());
        }
        let mut error = Buffer::EMPTY;
        // SAFETY: the handle was open and is not used again.
        let status = unsafe { (self.session.table.close)(handle, commit.into(), &mut error) };
        check(self.session.table.free, status, error)
    }
}

impl Drop for PluginStream {
    fn drop(&mut self) {
        let _ = self.close(false);
    }
}

impl Read for PluginStream {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        let (mut done, mut error) = (0, Buffer::EMPTY);
        let table = &self.session.table;
        // SAFETY: the stream is open and `data` is valid for writing.
        let status = unsafe {
            (table.read)(
                self.handle,
                data.as_mut_ptr(),
                data.len(),
                &mut done,
                &mut error,
            )
        };
        check(table.free, status, error)?;
        if done > data.len() {
            Err(misbehaved())
        } else {
            Ok(done)
        }
    }
}

impl Write for PluginStream {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let (mut done, mut error) = (0, Buffer::EMPTY);
        let table = &self.session.table;
        // SAFETY: the stream is open and `data` is valid for reading.
        let status = unsafe {
            (table.write)(
                self.handle,
                data.as_ptr(),
                data.len(),
                &mut done,
                &mut error,
            )
        };
        check(table.free, status, error)?;
        if done > data.len() {
            Err(misbehaved())
        } else {
            Ok(done)
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn misbehaved() -> io::Error {
    io::Error::other("the plugin reported an impossible length")
}

impl WriteStream for PluginStream {
    fn finish(mut self: Box<Self>) -> Result<()> {
        self.close(true)
    }
}

/// The file system behind a [`Session`].
pub struct SessionFs {
    session: Arc<Session>,
    info: Info,
}

impl SessionFs {
    pub fn new(session: Session) -> Result<Self> {
        let info = session.call(&Request::Info)?;
        Ok(Self {
            session: Arc::new(session),
            info,
        })
    }

    /// Only the built-in file system may claim to be the local one.
    #[cfg(any(feature = "host", test))]
    pub fn without_local(mut self) -> Self {
        self.info.caps = Caps(self.info.caps.0 & !Caps::LOCAL.0);
        self
    }
}

impl Vfs for SessionFs {
    fn label(&self) -> String {
        self.info.label.clone()
    }

    fn home(&self) -> VPath {
        self.info.home.clone()
    }

    fn caps(&self) -> Caps {
        self.info.caps
    }

    fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
        let mut entries: Vec<Entry> = self.session.call(&Request::List { path: dir.clone() })?;
        // A name with a slash could make a copy write outside its target.
        entries.retain(|entry| {
            !matches!(entry.name.as_str(), "" | "." | "..") && !entry.name.contains(['/', '\0'])
        });
        Ok(entries)
    }

    fn stat(&self, path: &VPath) -> Result<Entry> {
        self.session.call(&Request::Stat { path: path.clone() })
    }

    fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
        let request = OpenRequest::Read {
            path: path.clone(),
            offset,
        };
        Ok(Box::new(self.session.open(&request)?))
    }

    fn open_write(&self, path: &VPath, options: &WriteOptions) -> Result<Box<dyn WriteStream>> {
        let request = OpenRequest::Write {
            path: path.clone(),
            options: options.clone(),
        };
        unfinished::begins(self, path, options);
        let stream = self.session.open(&request);
        if stream.is_err() {
            unfinished::ends(self, path);
        }
        Ok(Box::new(stream?))
    }

    fn create_dir(&self, path: &VPath) -> Result<()> {
        self.session
            .call(&Request::CreateDir { path: path.clone() })
    }

    fn remove_file(&self, path: &VPath) -> Result<()> {
        let result = self
            .session
            .call(&Request::RemoveFile { path: path.clone() });
        unfinished::removed(self, path, result)
    }

    fn remove_dir(&self, path: &VPath) -> Result<()> {
        self.session
            .call(&Request::RemoveDir { path: path.clone() })
    }

    fn rename(&self, from: &VPath, to: &VPath, overwrite: bool) -> Result<()> {
        self.session.call::<()>(&Request::Rename {
            from: from.clone(),
            to: to.clone(),
            overwrite,
        })?;
        unfinished::ends(self, from);
        Ok(())
    }

    fn set_meta(&self, path: &VPath, change: &MetaChange) -> Result<()> {
        self.session.call(&Request::SetMeta {
            path: path.clone(),
            change: *change,
        })
    }

    fn create_symlink(&self, path: &VPath, target: &str) -> Result<()> {
        self.session.call(&Request::CreateSymlink {
            path: path.clone(),
            target: target.into(),
        })
    }

    fn space(&self, path: &VPath) -> Result<Space> {
        self.session.call(&Request::Space { path: path.clone() })
    }

    fn sync(&self, path: &VPath) -> Result<()> {
        self.session.call(&Request::Sync { path: path.clone() })
    }

    fn native_path(&self, path: &VPath) -> Option<PathBuf> {
        // Paths of the local file system mean the same on both sides.
        let is_local = self.caps().has(Caps::LOCAL);
        is_local.then(|| LocalFs.native_path(path)).flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serve;

    #[test]
    fn a_plugin_finds_local_files_where_other_programs_do() {
        let folder = tempfile::tempdir().unwrap();
        let root = LocalFs::from_native(folder.path());
        let handle = || serve::open_session(Arc::new(LocalFs));
        // SAFETY: the handle belongs to the table.
        let fs = || SessionFs::new(unsafe { Session::new(serve::TABLE, handle()) }).unwrap();
        assert!(fs().caps().has(Caps::LOCAL));
        assert_eq!(fs().native_path(&root).unwrap(), folder.path());
        ferro_vfs::conformance::check(&fs(), &root);

        // The other way round this would be a lie.
        let fs = fs().without_local();
        assert!(!fs.caps().has(Caps::LOCAL) && fs.caps().has(Caps::WRITE));
        assert_eq!(fs.native_path(&root), None);
    }
}
