use crate::{Caps, Entry, ErrorKind, ReadStream, Result, Space, VPath, VfsError, names};
use std::{
    ffi::CString,
    fs::{self, File, Metadata},
    io,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    time::SystemTime,
};

pub const CAPS: Caps = Caps(Caps::SET_MODE.0 | Caps::SYMLINK.0);

pub fn from_native(path: &Path) -> VPath {
    VPath::new(&names::from_os(path.as_os_str()))
}

pub fn to_native(path: &VPath) -> Option<PathBuf> {
    Some(names::to_os(path.as_str()).into())
}

pub fn parse(text: &str, base: &VPath) -> VPath {
    if let Some(rest) = text.strip_prefix('~')
        && (rest.is_empty() || rest.starts_with('/'))
        && let Some(home) = std::env::var_os("HOME")
    {
        return VPath::new(&format!("{}{rest}", names::from_os(&home)));
    }
    base.resolve(text)
}

pub fn show(path: &VPath) -> String {
    path.to_string()
}

pub fn list_virtual(path: &VPath) -> Result<Vec<Entry>> {
    Err(VfsError::new(ErrorKind::NotFound, path.to_string()))
}

pub fn is_hidden(name: &str, _meta: &Metadata) -> bool {
    name.starts_with('.')
}

pub fn mode(meta: &Metadata) -> Option<u32> {
    Some(meta.mode() & 0o7777)
}

pub fn remove_file(path: &Path) -> io::Result<()> {
    fs::remove_file(path)
}

fn c_path(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes()).map_err(|_| io::ErrorKind::InvalidFilename.into())
}

pub fn rename(from: &Path, to: &Path, overwrite: bool) -> io::Result<()> {
    if overwrite {
        return fs::rename(from, to);
    }
    if let Some(result) = rename_no_replace(from, to)? {
        return Ok(result);
    }
    // The file system cannot refuse atomically, so look first. A target that is
    // the same file is a change of letter case on a case-insensitive drive.
    match (fs::symlink_metadata(from), fs::symlink_metadata(to)) {
        (Ok(a), Ok(b)) if (a.dev(), a.ino()) != (b.dev(), b.ino()) => {
            Err(io::ErrorKind::AlreadyExists.into())
        }
        _ => fs::rename(from, to),
    }
}

/// `Ok(None)` means that the kernel or file system does not support it.
#[cfg(target_os = "linux")]
fn rename_no_replace(from: &Path, to: &Path) -> io::Result<Option<()>> {
    let (c_from, c_to) = (c_path(from)?, c_path(to)?);
    // Called by number, since glibc has had the wrapper only since 2.28 and musl
    // for even less time.
    // SAFETY: both pointers are valid, NUL-terminated strings.
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            c_from.as_ptr(),
            libc::AT_FDCWD,
            c_to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        return Ok(Some(()));
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        Some(libc::ENOSYS | libc::EINVAL | libc::ENOTSUP) => Ok(None),
        // Let the caller tell a real collision from a change of letter case.
        Some(libc::EEXIST) => Ok(None),
        _ => Err(error),
    }
}

#[cfg(not(target_os = "linux"))]
fn rename_no_replace(_from: &Path, _to: &Path) -> io::Result<Option<()>> {
    Ok(None)
}

pub fn set_modified(path: &Path, time: SystemTime) -> io::Result<()> {
    // Opening for reading is enough on Unix and also works for folders.
    File::open(path)?.set_modified(time)
}

pub fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

pub fn create_symlink(path: &Path, target: &Path) -> Result<()> {
    Ok(std::os::unix::fs::symlink(target, path)?)
}

pub fn space(path: &Path) -> Result<Space> {
    let path = c_path(path)?;
    // SAFETY: statvfs is plain data for which all-zero is valid.
    let mut info: libc::statvfs64 = unsafe { std::mem::zeroed() };
    // SAFETY: the path is NUL-terminated and `info` outlives the call.
    if unsafe { libc::statvfs64(path.as_ptr(), &mut info) } != 0 {
        return Err(io::Error::last_os_error().into());
    }
    let block = info.f_frsize;
    #[allow(
        clippy::unnecessary_cast,
        reason = "the field widths differ between targets"
    )]
    Ok(Space {
        total: info.f_blocks as u64 * block as u64,
        free: info.f_bavail as u64 * block as u64,
    })
}

/// Writes everything cached for the volume that holds `path`.
#[cfg(target_os = "linux")]
pub fn sync(path: &Path) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let folder = File::open(path)?;
    // SAFETY: the descriptor is open for the duration of the call.
    if unsafe { libc::syncfs(folder.as_raw_fd()) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(target_os = "linux"))]
pub fn sync(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

/// Opens a file so that reading it shows what the drive has.
pub fn open_uncached(path: &Path) -> Result<ReadStream> {
    let file = File::open(path)?;
    // Only what has been written can be forgotten.
    file.sync_all()?;
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: the descriptor is open for the duration of the call.
        let error =
            unsafe { libc::posix_fadvise64(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) };
        if error != 0 {
            return Err(io::Error::from_raw_os_error(error).into());
        }
    }
    Ok(Box::new(file))
}
