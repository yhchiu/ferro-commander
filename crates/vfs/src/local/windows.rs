use super::to_millis;
use crate::{Caps, Entry, ErrorKind, Kind, ReadStream, Result, Space, VPath, VfsError, names};
use std::{
    borrow::Cow,
    ffi::OsString,
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
    sync::Arc,
    time::SystemTime,
};
use windows_sys::Win32::Foundation::ERROR_PRIVILEGE_NOT_HELD;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL,
    FILE_ATTRIBUTE_NOT_CONTENT_INDEXED, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_READONLY,
    FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM, FILE_ATTRIBUTE_TEMPORARY, FILE_BASIC_INFO,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_NO_BUFFERING, FILE_READ_ATTRIBUTES,
    FILE_WRITE_ATTRIBUTES, FileBasicInfo, GetDiskFreeSpaceExW, GetLogicalDrives, MoveFileExW,
    SetFileInformationByHandle,
};

/// Creating symbolic links needs a privilege that ordinary accounts lack, so
/// links are copied as the files they point to. The user can still ask for one.
pub const CAPS: Caps = Caps::SET_MARKS;

/// Folder of the virtual tree that holds network shares: `\\server\share`
/// is `/UNC/server/share`.
const UNC: &str = "UNC";

pub fn from_native(path: &Path) -> VPath {
    let mut result = VPath::root();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => {
                result = match prefix.kind() {
                    Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
                        VPath::root().child(&format!("{}:", letter.to_ascii_uppercase() as char))
                    }
                    Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
                        VPath::root()
                            .child(UNC)
                            .child(&names::from_os(server))
                            .child(&names::from_os(share))
                    }
                    _ => VPath::root().child(&names::from_os(prefix.as_os_str()).replace('\\', "")),
                }
            }
            Component::Normal(name) => result = result.child(&names::from_os(name)),
            Component::ParentDir => result = result.parent().unwrap_or(result),
            Component::RootDir | Component::CurDir => {}
        }
    }
    result
}

fn is_drive(segment: &str) -> bool {
    matches!(segment.as_bytes(), [letter, b':'] if letter.is_ascii_alphabetic())
}

pub fn to_native(path: &VPath) -> Option<PathBuf> {
    let mut segments = path.segments();
    let first = segments.next()?;
    let mut native = OsString::new();
    if is_drive(first) {
        native.push(first);
    } else if first.eq_ignore_ascii_case(UNC) {
        native.push(r"\\");
        native.push(names::to_os(segments.next()?));
        native.push(r"\");
        native.push(names::to_os(segments.next()?));
    } else {
        return None;
    }
    native.push(r"\");
    let mut native = PathBuf::from(native);
    native.extend(segments.map(|name| names::to_os(&possible(name))));
    Some(native)
}

/// Servers and archives have names that Windows does not allow. The worst are those with
/// a backslash, which would lead to another folder. Such characters are replaced by ones
/// that look alike.
fn possible(name: &str) -> Cow<'_, str> {
    let is_dots = name.trim_end_matches(['.', ' ']).is_empty();
    let look_alike = |c: char| match c {
        // Windows removes these at the end, and may then see `..`.
        '.' if is_dots => Some('．'),
        ' ' if is_dots => Some('␣'),
        '\\' => Some('＼'),
        ':' => Some('：'),
        '*' => Some('＊'),
        '?' => Some('？'),
        '"' => Some('＂'),
        '<' => Some('＜'),
        '>' => Some('＞'),
        '|' => Some('｜'),
        '\0'..='\x1F' => char::from_u32(0x2400 + u32::from(c)),
        _ => None,
    };
    if name.chars().any(|c| look_alike(c).is_some()) {
        Cow::Owned(name.chars().map(|c| look_alike(c).unwrap_or(c)).collect())
    } else {
        Cow::Borrowed(name)
    }
}

pub fn parse(text: &str, base: &VPath) -> VPath {
    let slashed = text.replace('\\', "/");
    if let Some(rest) = slashed.strip_prefix('~')
        && (rest.is_empty() || rest.starts_with('/'))
        && let Some(home) = std::env::var_os("USERPROFILE")
    {
        return from_native(Path::new(&home)).resolve(rest.trim_start_matches('/'));
    }
    if let Some(share) = slashed.strip_prefix("//") {
        return VPath::new(&format!("/{UNC}/{share}"));
    }
    let first = slashed
        .split('/')
        .find(|segment| !segment.is_empty())
        .unwrap_or("");
    if is_drive(first) {
        let path = VPath::new(&slashed);
        let rest = &path.as_str()[first.len() + 1..];
        return VPath::new(&format!("/{}{rest}", first.to_ascii_uppercase()));
    }
    if slashed.starts_with('/') && first != UNC && !first.is_empty() {
        // `\folder` means a folder on the current drive.
        let drive = base.segments().next().filter(|segment| is_drive(segment));
        if let Some(drive) = drive {
            return VPath::new(&format!("/{drive}{slashed}"));
        }
    }
    base.resolve(&slashed)
}

pub fn show(path: &VPath) -> String {
    match to_native(path) {
        Some(native) => names::display(&names::from_os(native.as_os_str())).into_owned(),
        None => path.to_string(),
    }
}

pub fn list_virtual(path: &VPath) -> Result<Vec<Entry>> {
    if !path.is_root() {
        return Err(VfsError::new(ErrorKind::Unsupported, show(path)));
    }
    // SAFETY: takes no arguments.
    let drives = unsafe { GetLogicalDrives() };
    Ok((0..26u8)
        .filter(|bit| drives & (1 << bit) != 0)
        .map(|bit| Entry::new(format!("{}:", (b'A' + bit) as char), Kind::Dir))
        .collect())
}

pub fn is_hidden(_name: &str, meta: &Metadata) -> bool {
    meta.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0
}

pub fn mode(_meta: &Metadata) -> Option<u32> {
    None
}

/// Drives that do not keep a time have zero there.
pub fn created(meta: &Metadata) -> Option<i64> {
    let time = meta.created().ok().filter(|_| meta.creation_time() != 0);
    time.map(to_millis)
}

pub fn accessed(meta: &Metadata) -> Option<i64> {
    let time = meta.accessed().ok();
    time.filter(|_| meta.last_access_time() != 0).map(to_millis)
}

pub fn attributes(meta: &Metadata) -> Option<u32> {
    Some(meta.file_attributes())
}

/// The owner does not come with a list, and asking for it takes longer than everything else.
#[derive(Default)]
pub struct Owners {}

impl Owners {
    pub fn of(&mut self, _meta: &Metadata) -> [Option<Arc<str>>; 2] {
        [None, None]
    }
}

pub fn is_online_only(meta: &Metadata) -> bool {
    is_elsewhere(meta.file_attributes())
}

/// Whether these attributes say that reading the file fetches it from somewhere.
fn is_elsewhere(attributes: u32) -> bool {
    /// OneDrive and others that use the interface that came with Windows 10
    const RECALL: u32 = FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS | FILE_ATTRIBUTE_RECALL_ON_OPEN;
    // Older programs. Dropbox was seen to leave the first of these on files that are
    // complete again, but not the second one.
    const STUB: u32 = FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_REPARSE_POINT;
    attributes & RECALL != 0 || attributes & STUB == STUB
}

pub fn remove_file(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0 {
        // A link to a folder is removed like a folder. A real folder with
        // contents makes this fail, which is what the caller expects.
        return fs::remove_dir(path);
    }
    if meta.permissions().readonly() {
        clear_readonly(path)?;
    }
    fs::remove_file(path)
}

fn is_readonly(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.permissions().readonly())
}

/// Removes the mark from a file or from a link itself.
fn clear_readonly(path: &Path) -> io::Result<()> {
    let mut permissions = fs::symlink_metadata(path)?.permissions();
    #[allow(
        clippy::permissions_set_readonly_false,
        reason = "this is the Windows attribute"
    )]
    permissions.set_readonly(false);
    fs::set_permissions(path, permissions)
}

pub fn copy_extras(_from: &Path, _to: &Path) -> io::Result<()> {
    Ok(())
}

/// Encodes a path for the Windows API, using the `\\?\` form for paths beyond
/// the traditional length limit. Windows 7 has no other way to reach those.
fn wide(path: &Path) -> Vec<u16> {
    let plain: Vec<u16> = path.as_os_str().encode_wide().collect();
    let mut wide = if plain.len() < 248 {
        plain
    } else {
        let backslash = u16::from(b'\\');
        let (prefix, rest) = if plain.starts_with(&[backslash, backslash]) {
            (r"\\?\UNC\", &plain[2..])
        } else {
            (r"\\?\", &plain[..])
        };
        OsString::from(prefix)
            .encode_wide()
            .chain(rest.iter().copied())
            .collect()
    };
    wide.push(0);
    wide
}

fn check(success: i32) -> io::Result<()> {
    if success != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

pub fn rename(from: &Path, to: &Path, overwrite: bool) -> io::Result<()> {
    if overwrite {
        return match fs::rename(from, to) {
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied && is_readonly(to) => {
                // Whoever wants to replace a file means this one too.
                clear_readonly(to)?;
                fs::rename(from, to).inspect_err(|_| {
                    let _ = set_marks(to, Some(true), None);
                })
            }
            result => result,
        };
    }
    let (from, to) = (wide(from), wide(to));
    // SAFETY: both strings are NUL-terminated and outlive the call.
    check(unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) })
}

pub fn set_modified(path: &Path, time: SystemTime) -> io::Result<()> {
    OpenOptions::new()
        .access_mode(FILE_WRITE_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?
        .set_modified(time)
}

pub fn set_mode(_path: &Path, _mode: u32) -> io::Result<()> {
    Ok(())
}

pub fn set_marks(path: &Path, readonly: Option<bool>, hidden: Option<bool>) -> Result<()> {
    /// What can be set at all. The rest describes how a file is stored.
    const SETTABLE: u32 = FILE_ATTRIBUTE_READONLY
        | FILE_ATTRIBUTE_HIDDEN
        | FILE_ATTRIBUTE_SYSTEM
        | FILE_ATTRIBUTE_ARCHIVE
        | FILE_ATTRIBUTE_TEMPORARY
        | FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED;
    // Follows a link, like everything else that is changed here.
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    let old = file.metadata()?.file_attributes() & SETTABLE;
    let mut new = old;
    for (mark, is_set) in [
        (FILE_ATTRIBUTE_READONLY, readonly),
        (FILE_ATTRIBUTE_HIDDEN, hidden),
    ] {
        match is_set {
            Some(true) => new |= mark,
            Some(false) => new &= !mark,
            None => {}
        }
    }
    if new == old {
        return Ok(());
    }
    if new == 0 {
        // Zero means that nothing changes, which it does for the times.
        new = FILE_ATTRIBUTE_NORMAL;
    }
    let info = FILE_BASIC_INFO {
        CreationTime: 0,
        LastAccessTime: 0,
        LastWriteTime: 0,
        ChangeTime: 0,
        FileAttributes: new,
    };
    // SAFETY: the file is open, and the pointer is to a value of the kind and size that
    // the call is told.
    let success = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileBasicInfo,
            (&raw const info).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    };
    Ok(check(success)?)
}

/// What a link says. Relative ones have the same form as on other systems, so that copies
/// lead somewhere there as well.
pub fn link_text(target: &Path) -> String {
    let text = names::from_os(target.as_os_str());
    match target.has_root() {
        true => text,
        false => text.replace('\\', "/"),
    }
}

pub fn create_symlink(path: &Path, target: &Path) -> Result<()> {
    // With slashes, as links from servers and archives have, Windows creates the link, but
    // cannot follow it.
    let target = &names::to_os(&names::from_os(target.as_os_str()).replace('/', r"\"));
    // There are different links for folders.
    let place = path.parent().unwrap_or(path).join(target);
    let result = if place.is_dir() {
        std::os::windows::fs::symlink_dir(target, path)
    } else {
        std::os::windows::fs::symlink_file(target, path)
    };
    result.map_err(link_error)?;
    // Wine says that it has created one, and does nothing.
    path.symlink_metadata()
        .map_err(|_| VfsError::from(ErrorKind::Unsupported))?;
    Ok(())
}

fn link_error(error: io::Error) -> VfsError {
    let has_no_right = error.raw_os_error() == Some(ERROR_PRIVILEGE_NOT_HELD as i32);
    let mut result = VfsError::from(error);
    if has_no_right {
        result.kind = ErrorKind::PermissionDenied;
        result.detail = Some(VfsError::NO_RIGHT_TO_LINK.to_owned());
    }
    result
}

pub fn space(path: &Path) -> Result<Space> {
    let path = wide(path);
    let (mut free, mut total) = (0u64, 0u64);
    // SAFETY: the string is NUL-terminated and the results outlive the call.
    check(unsafe {
        GetDiskFreeSpaceExW(path.as_ptr(), &mut free, &mut total, std::ptr::null_mut())
    })?;
    Ok(Space { total, free })
}

/// Windows writes to removable drives without delay unless the user opted into
/// caching, in which case ejecting the drive flushes it.
pub fn sync(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// Opens a file so that reading it shows what the drive has. The system writes
/// what it still has in memory first.
pub fn open_uncached(path: &Path) -> Result<ReadStream> {
    let mut options = OpenOptions::new();
    options.read(true).custom_flags(FILE_FLAG_NO_BUFFERING);
    match options.open(path) {
        Ok(file) => Ok(Box::new(Uncached::new(file))),
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => {
            // Not every file system can do that.
            Ok(Box::new(File::open(path)?))
        }
        Err(error) => Err(error.into()),
    }
}

/// Places in the file, places in memory and lengths have to be multiples of
/// this, which is the largest sector there is.
const SECTOR: usize = 4096;
const UNCACHED_BLOCK: usize = 1 << 20;

struct Uncached {
    file: File,
    buffer: Vec<u8>,
    /// Where the block begins in the buffer.
    start: usize,
    /// The part of the block that was not handed out yet.
    unread: std::ops::Range<usize>,
    is_over: bool,
}

impl Uncached {
    fn new(file: File) -> Self {
        let buffer = vec![0; UNCACHED_BLOCK + SECTOR];
        Self {
            file,
            start: buffer.as_ptr().align_offset(SECTOR),
            buffer,
            unread: 0..0,
            is_over: false,
        }
    }
}

impl Read for Uncached {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        if self.unread.is_empty() && !self.is_over {
            let block = &mut self.buffer[self.start..][..UNCACHED_BLOCK];
            let count = self.file.read(block)?;
            self.unread = 0..count;
            // Only the last sector is incomplete.
            self.is_over = count % SECTOR != 0 || count == 0;
        }
        let count = data.len().min(self.unread.len());
        let from = self.start + self.unread.start;
        data[..count].copy_from_slice(&self.buffer[from..from + count]);
        self.unread.start += count;
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LocalFs, Vfs as _};
    use std::os::windows::ffi::OsStringExt;

    #[test]
    fn native_paths_round_trip() {
        for (native, virtual_path) in [
            (r"C:\", "/C:"),
            (r"C:\Users\me", "/C:/Users/me"),
            (r"\\nas\media\film", "/UNC/nas/media/film"),
        ] {
            assert_eq!(from_native(Path::new(native)).as_str(), virtual_path);
            assert_eq!(
                to_native(&VPath::new(virtual_path)).unwrap(),
                Path::new(native)
            );
        }
        assert_eq!(to_native(&VPath::root()), None);
        assert_eq!(to_native(&VPath::new("/UNC/nas")), None);
    }

    #[test]
    fn attributes_tell_which_files_are_elsewhere() {
        const PINNED: u32 = 0x0008_0000;
        const SPARSE: u32 = 0x200;
        for (attributes, expected) in [
            (FILE_ATTRIBUTE_NORMAL, false),
            (FILE_ATTRIBUTE_ARCHIVE | PINNED, false),
            // Of OneDrive: complete, and only online
            (FILE_ATTRIBUTE_ARCHIVE | FILE_ATTRIBUTE_REPARSE_POINT, false),
            (0x0050_1620, true),
            (FILE_ATTRIBUTE_RECALL_ON_OPEN, true),
            // Of Dropbox: only online, and complete again
            (
                FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_REPARSE_POINT | SPARSE,
                true,
            ),
            (FILE_ATTRIBUTE_OFFLINE, false),
        ] {
            assert_eq!(is_elsewhere(attributes), expected, "{attributes:#x}");
        }
    }

    #[test]
    fn names_stay_in_their_folder() {
        for (name, expected) in [
            (r"..\..\evil.exe", r"C:\in\..＼..＼evil.exe"),
            (r"D:\evil.exe", r"C:\in\D：＼evil.exe"),
            (r"\\nas\evil", r"C:\in\＼＼nas＼evil"),
            ("notes.txt:hidden", r"C:\in\notes.txt：hidden"),
            ("what?\n", r"C:\in\what？␊"),
            (".. ", r"C:\in\．．␣"),
            ("a..b .txt", r"C:\in\a..b .txt"),
        ] {
            let path = VPath::new("/C:/in").child(name);
            assert_eq!(to_native(&path).unwrap(), Path::new(expected));
        }
    }

    #[test]
    fn typed_paths_are_understood() {
        let base = VPath::new("/C:/Users");
        for (typed, expected) in [
            (r"d:\music", "/D:/music"),
            (r"..\Windows", "/C:/Windows"),
            (r"\temp", "/C:/temp"),
            (r"\\nas\media", "/UNC/nas/media"),
            ("me/docs", "/C:/Users/me/docs"),
        ] {
            assert_eq!(parse(typed, &base).as_str(), expected, "{typed}");
        }
    }

    #[test]
    fn users_without_the_right_to_create_links_learn_about_it() {
        let error = |code| link_error(io::Error::from_raw_os_error(code));
        let refused = error(1314);
        assert_eq!(refused.kind, ErrorKind::PermissionDenied);
        assert_eq!(refused.detail.unwrap(), VfsError::NO_RIGHT_TO_LINK);
        let denied = error(5);
        assert_eq!(
            (denied.kind, denied.detail),
            (ErrorKind::PermissionDenied, None)
        );
    }

    #[test]
    fn attributes_come_with_a_list() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a"), b"x").unwrap();
        let entry = &LocalFs.list(&from_native(dir.path())).unwrap()[0];
        let attributes = entry.attributes.unwrap();
        assert_ne!(attributes, 0);
        assert_eq!(attributes & FILE_ATTRIBUTE_DIRECTORY, 0);
        assert_eq!(
            (entry.owner.as_deref(), entry.group.as_deref()),
            (None, None)
        );
        assert!(entry.created.is_some() && entry.accessed.is_some());
    }

    #[test]
    fn long_paths_get_the_verbatim_prefix() {
        let long = format!(r"C:\{}", "a\\".repeat(200));
        let encoded = OsString::from_wide(&wide(Path::new(&long)));
        assert!(encoded.to_str().unwrap().starts_with(r"\\?\C:\"));
    }
}
