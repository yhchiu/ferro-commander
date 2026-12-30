use super::to_millis;
use crate::{Caps, Entry, ErrorKind, ReadStream, Result, Space, VPath, VfsError, names};
use std::{
    collections::BTreeMap,
    ffi::{CStr, CString},
    fs::{self, File, Metadata},
    io,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    ptr,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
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

/// Not every drive keeps this.
pub fn created(meta: &Metadata) -> Option<i64> {
    meta.created().ok().map(to_millis)
}

pub fn accessed(meta: &Metadata) -> Option<i64> {
    meta.accessed().ok().map(to_millis)
}

pub fn attributes(_meta: &Metadata) -> Option<u32> {
    None
}

/// The names of users and groups. Each of them is asked for only once, since the answer
/// can come from a server.
#[derive(Default)]
pub struct Owners {
    users: BTreeMap<u32, Arc<str>>,
    groups: BTreeMap<u32, Arc<str>>,
}

impl Owners {
    /// The user and the group.
    pub fn of(&mut self, meta: &Metadata) -> [Option<Arc<str>>; 2] {
        let (user, group) = (meta.uid(), meta.gid());
        let known = |name: Option<String>, id: u32| name.unwrap_or_else(|| id.to_string()).into();
        let user = self.users.entry(user);
        let user = user.or_insert_with_key(|id| known(user_name(*id), *id));
        let group = self.groups.entry(group);
        let group = group.or_insert_with_key(|id| known(group_name(*id), *id));
        [Some(user.clone()), Some(group.clone())]
    }
}

/// `None` if the system does not know the user, or nobody answers.
fn user_name(id: u32) -> Option<String> {
    // SAFETY: an empty record is fine, since the function fills it in.
    let mut record: libc::passwd = unsafe { std::mem::zeroed() };
    with_space(|space| {
        let mut found = ptr::null_mut();
        // SAFETY: all pointers are valid, and the length is that of the space.
        let code = unsafe {
            let (start, len) = (space.as_mut_ptr().cast(), space.len());
            libc::getpwuid_r(id, &mut record, start, len, &mut found)
        };
        // SAFETY: if something was found, the name is in the space and ends with a zero.
        let name = || unsafe { CStr::from_ptr((*found).pw_name) };
        (
            code,
            (!found.is_null()).then(|| name().to_string_lossy().into_owned()),
        )
    })
}

fn group_name(id: u32) -> Option<String> {
    // SAFETY: an empty record is fine, since the function fills it in.
    let mut record: libc::group = unsafe { std::mem::zeroed() };
    with_space(|space| {
        let mut found = ptr::null_mut();
        // SAFETY: all pointers are valid, and the length is that of the space.
        let code = unsafe {
            let (start, len) = (space.as_mut_ptr().cast(), space.len());
            libc::getgrgid_r(id, &mut record, start, len, &mut found)
        };
        // SAFETY: if something was found, the name is in the space and ends with a zero.
        let name = || unsafe { CStr::from_ptr((*found).gr_name) };
        (
            code,
            (!found.is_null()).then(|| name().to_string_lossy().into_owned()),
        )
    })
}

/// Gives more and more space to `ask` until the answer fits. A group with thousands of
/// members needs a lot.
fn with_space(mut ask: impl FnMut(&mut [u8]) -> (i32, Option<String>)) -> Option<String> {
    let mut space = vec![0; 1024];
    loop {
        match ask(&mut space) {
            (libc::ERANGE, _) if space.len() < 1 << 24 => space.resize(space.len() * 4, 0),
            (_, name) => return name,
        }
    }
}

/// Nothing tells on these systems.
pub fn is_online_only(_meta: &Metadata) -> bool {
    false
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
    let path = c_path(path)?;
    // Whole seconds are rounded down, also before the epoch.
    let (seconds, nanos) = match time.duration_since(UNIX_EPOCH) {
        Ok(after) => (after.as_secs() as i64, after.subsec_nanos()),
        Err(before) => match before.duration() {
            exact if exact.subsec_nanos() == 0 => (-(exact.as_secs() as i64), 0),
            before => {
                let nanos = 1_000_000_000 - before.subsec_nanos();
                (-(before.as_secs() as i64) - 1, nanos)
            }
        },
    };
    let unchanged = libc::timespec {
        tv_sec: 0,
        tv_nsec: libc::UTIME_OMIT,
    };
    let modified = libc::timespec {
        tv_sec: seconds as libc::time_t,
        tv_nsec: nanos as libc::c_long,
    };
    // Nothing is opened: one may own a file without being allowed to read it, and a pipe
    // would wait for somebody at its other end.
    // SAFETY: the path is NUL-terminated, and there are the two times that are needed.
    let result = unsafe {
        let times = [unchanged, modified];
        libc::utimensat(libc::AT_FDCWD, path.as_ptr(), times.as_ptr(), 0)
    };
    match result {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

pub fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

/// The largest value and the longest list of names that the kernel allows.
#[cfg(target_os = "linux")]
const MAX_EXTRA: usize = 1 << 16;

/// What belongs to the user and not to the system.
#[cfg(target_os = "linux")]
fn is_kept(name: &[u8]) -> bool {
    // The permissions of the group mean something else in the presence of such a list.
    let lists = [&b"system.posix_acl_access"[..], b"system.posix_acl_default"];
    name.starts_with(b"user.") || lists.contains(&name)
}

#[cfg(target_os = "linux")]
pub fn copy_extras(from: &Path, to: &Path) -> io::Result<()> {
    fn check(size: libc::ssize_t) -> io::Result<usize> {
        usize::try_from(size).map_err(|_| io::Error::last_os_error())
    }
    let (from, to) = (c_path(from)?, c_path(to)?);
    let mut names = vec![0u8; MAX_EXTRA];
    // SAFETY: the path is NUL-terminated, and no more is written than the buffer holds.
    let size = unsafe { libc::listxattr(from.as_ptr(), names.as_mut_ptr().cast(), names.len()) };
    let size = match check(size) {
        // Not every file system has them.
        Err(error) if error.raw_os_error() == Some(libc::ENOTSUP) => return Ok(()),
        size => size?,
    };
    let mut value = Vec::new();
    let mut result = Ok(());
    for name in names[..size].split_inclusive(|byte| *byte == 0) {
        let Ok(name) = CStr::from_bytes_with_nul(name) else {
            continue;
        };
        if !is_kept(name.to_bytes()) {
            continue;
        }
        value.resize(MAX_EXTRA, 0u8);
        // SAFETY: both strings are NUL-terminated, and no more is written than the buffer
        // holds.
        let size = unsafe {
            let buffer = value.as_mut_ptr().cast();
            libc::getxattr(from.as_ptr(), name.as_ptr(), buffer, value.len())
        };
        let copied = check(size).and_then(|size| {
            // SAFETY: both strings are NUL-terminated, and `size` bytes of the buffer have
            // just been written.
            let result = unsafe {
                let value = value.as_ptr().cast();
                libc::setxattr(to.as_ptr(), name.as_ptr(), value, size, 0)
            };
            check(result as libc::ssize_t).map(drop)
        });
        // The others may still work.
        result = result.and(copied);
    }
    result
}

#[cfg(not(target_os = "linux"))]
pub fn copy_extras(_from: &Path, _to: &Path) -> io::Result<()> {
    Ok(())
}

/// There are no such marks here: the permissions tell who can write, and the name whether
/// a file is hidden.
pub fn set_marks(_path: &Path, _readonly: Option<bool>, _hidden: Option<bool>) -> Result<()> {
    Err(ErrorKind::Unsupported.into())
}

/// What a link says.
pub fn link_text(target: &Path) -> String {
    names::from_os(target.as_os_str())
}

pub fn create_symlink(path: &Path, target: &Path) -> Result<()> {
    std::os::unix::fs::symlink(target, path).map_err(|error| match error.raw_os_error() {
        // Nobody may create them where the file system has none.
        Some(libc::EPERM) => VfsError::new(ErrorKind::Unsupported, error.to_string()),
        _ => error.into(),
    })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owners_without_a_name_are_numbers() {
        assert_eq!(user_name(0).as_deref(), Some("root"));
        assert!(group_name(0).is_some());
        // Nobody has these, not even a user that an answer of a server made up.
        assert_eq!(user_name(3_999_999_999), None);
        assert_eq!(group_name(3_999_999_999), None);
        let mut owners = Owners::default();
        let meta = fs::metadata("/").unwrap();
        let [user, _] = owners.of(&meta);
        assert_eq!(user.as_deref(), Some("root"));
        // The second time, nobody is asked.
        owners.users.insert(0, "somebody".into());
        let [user, _] = owners.of(&meta);
        assert_eq!(user.as_deref(), Some("somebody"));
    }

    #[test]
    fn answers_get_as_much_space_as_they_need() {
        let mut lengths = Vec::new();
        let name = with_space(|space| {
            lengths.push(space.len());
            match space.len() > 5000 {
                true => (0, Some("many".to_owned())),
                false => (libc::ERANGE, None),
            }
        });
        assert_eq!(name.as_deref(), Some("many"));
        assert_eq!(lengths, [1024, 4096, 16_384]);
        assert_eq!(with_space(|_| (libc::ERANGE, None)), None);
        assert_eq!(with_space(|_| (libc::EIO, None)), None);
    }
}
