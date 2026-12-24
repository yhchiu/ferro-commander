//! The recycle bin of Windows.
//!
//! Every drive has a folder for every user, `$Recycle.Bin\S-1-5-…`. For each item, there is
//! `$R` and some characters, which is the item itself, and `$I` with the same characters,
//! which are the notes about it. This has been so since Windows Vista.

use super::Trashed;
use ferro_vfs::{ErrorKind, Result, VfsError};
use std::{
    ffi::OsString,
    fs, io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, LocalFree},
    Security::{
        Authorization::ConvertSidToStringSidW, GetTokenInformation, TOKEN_QUERY, TOKEN_USER,
        TokenUser,
    },
    Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives},
    System::Threading::{GetCurrentProcess, OpenProcessToken},
    UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
        FOF_WANTNUKEWARNING, SHCNE_UPDATEDIR, SHCNF_PATHW, SHChangeNotify, SHFILEOPSTRUCTW,
        SHFileOperationW,
    },
};

/// What `GetDriveTypeW` says about hard disks. Others have no bin.
const DRIVE_FIXED: u32 = 3;
/// More than any path on Windows has.
const MAX_PATH_LENGTH: usize = 1 << 15;

pub fn trash(path: &Path) -> Result<()> {
    // The list of names ends with an empty one.
    let names: Vec<u16> = path.as_os_str().encode_wide().chain([0, 0]).collect();
    // SAFETY: zero is valid for every field.
    let mut operation: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    operation.wFunc = FO_DELETE;
    operation.pFrom = names.as_ptr();
    // Windows asks before it deletes for good what does not fit into the bin.
    operation.fFlags =
        (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOF_WANTNUKEWARNING)
            as u16;
    // SAFETY: the structure and the names it points to outlive the call.
    let code = unsafe { SHFileOperationW(&mut operation) };
    match code {
        0 if operation.fAnyOperationsAborted == 0 => Ok(()),
        0 => Err(ErrorKind::Cancelled.into()),
        // These codes are peculiar to this function.
        0x78 => Err(ErrorKind::PermissionDenied.into()),
        2 | 0x7C => Err(ErrorKind::NotFound.into()),
        32 => Err(ErrorKind::InUse.into()),
        code => Err(VfsError::other(format!("SHFileOperation: error {code:#x}"))),
    }
}

pub fn list() -> Result<Vec<Trashed>> {
    let mut items = Vec::new();
    for bin in bins()? {
        match list_bin(&bin) {
            Ok(found) => items.extend(found),
            // Nothing was deleted there so far.
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => log::warn!("cannot list {}: {error}", bin.display()),
        }
    }
    Ok(items)
}

pub fn has_changed() {
    for bin in bins().into_iter().flatten().filter(|bin| bin.exists()) {
        let path: Vec<u16> = bin.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: the string is NUL-terminated and outlives the call.
        unsafe {
            let path = path.as_ptr().cast();
            SHChangeNotify(SHCNE_UPDATEDIR as i32, SHCNF_PATHW, path, null());
        }
    }
}

/// The folders for this user.
fn bins() -> Result<impl Iterator<Item = PathBuf>> {
    let user = current_user()?;
    Ok(hard_disks().map(move |drive| drive.join("$Recycle.Bin").join(&user)))
}

fn hard_disks() -> impl Iterator<Item = PathBuf> {
    // SAFETY: there is nothing to get wrong.
    let drives = unsafe { GetLogicalDrives() };
    let present = (0..26u8).filter(move |index| drives & (1 << index) != 0);
    let roots = present.map(|index| format!(r"{}:\", char::from(b'A' + index)));
    let is_fixed = |root: &String| {
        let root: Vec<u16> = root.encode_utf16().chain([0]).collect();
        // SAFETY: the string is NUL-terminated.
        unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_FIXED }
    };
    roots.filter(is_fixed).map(PathBuf::from)
}

/// The number that Windows knows this user by, such as `S-1-5-21-1-2-3-1001`.
fn current_user() -> io::Result<OsString> {
    let check = |success: i32| match success {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    };
    let mut token = null_mut();
    // SAFETY: the handle of this process needs no care, and the result outlives the call.
    check(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) })?;
    // The number follows the structure that points to it. This is of the right alignment.
    let mut buffer = [0u64; 32];
    let mut size = 0;
    // SAFETY: the token is open, and no more is written than the buffer holds.
    let result = check(unsafe {
        let room = size_of_val(&buffer) as u32;
        let data = buffer.as_mut_ptr().cast();
        GetTokenInformation(token, TokenUser, data, room, &mut size)
    });
    // SAFETY: the token was opened above and is not used anymore.
    unsafe { CloseHandle(token) };
    result?;
    let mut text = null_mut();
    // SAFETY: the call above has filled the buffer with this structure and what it points to,
    // and the result outlives the call.
    check(unsafe {
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        ConvertSidToStringSidW(user.User.Sid, &mut text)
    })?;
    // SAFETY: the call above has made a NUL-terminated string, which is freed once.
    unsafe {
        let length = (0..).take_while(|at| *text.add(*at) != 0).count();
        let name = OsString::from_wide(std::slice::from_raw_parts(text, length));
        LocalFree(text.cast());
        Ok(name)
    }
}

/// Lists the items of a bin that have notes.
fn list_bin(bin: &Path) -> io::Result<Vec<Trashed>> {
    let mut items = Vec::new();
    for file in fs::read_dir(bin)? {
        let notes = file?.path();
        let name = notes.file_name().and_then(|name| name.to_str());
        let Some(id) = name.and_then(|name| name.strip_prefix("$I")) else {
            continue;
        };
        let item = fs::read(&notes).ok().and_then(|data| {
            let (original, deleted) = read_notes(&data)?;
            Trashed::new(
                &bin.join(format!("$R{id}")),
                notes.clone(),
                &original,
                deleted,
            )
        });
        items.extend(item);
    }
    Ok(items)
}

/// Reads where an item was, and when it was deleted.
fn read_notes(data: &[u8]) -> Option<(PathBuf, Option<i64>)> {
    let number = |at: usize| Some(u64::from_le_bytes(data.get(at..at + 8)?.try_into().ok()?));
    let path = match number(0)? {
        // Up to Windows 8.1, there is room for 260 characters.
        1 => data.get(24..)?,
        // Since then, their number comes first.
        2 => {
            let count = u32::from_le_bytes(data.get(24..28)?.try_into().ok()?) as usize;
            data.get(28..)?.get(..count.min(MAX_PATH_LENGTH) * 2)?
        }
        _ => return None,
    };
    let (path, _) = path.as_chunks::<2>();
    let path = path.iter().map(|unit| u16::from_le_bytes(*unit));
    let path: Vec<u16> = path.take_while(|unit| *unit != 0).collect();
    let path = PathBuf::from(OsString::from_wide(&path));
    // Whoever writes notes of their own must not get files to unexpected places.
    let is_whole = path.is_absolute() && !path.components().any(|part| part.as_os_str() == "..");
    // Windows counts steps of 100 nanoseconds since 1601.
    let deleted = i64::try_from(number(16)? / 10_000).ok();
    let deleted = deleted.and_then(|time| time.checked_sub(11_644_473_600_000));
    is_whole.then_some((path, deleted))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferro_vfs::Kind;

    /// 2026-01-02 03:04:05 UTC, in both ways to count.
    const DELETED: (u64, i64) = (134_117_966_450_000_000, 1_767_323_045_000);

    fn notes(version: u64, path: &str) -> Vec<u8> {
        let mut data = version.to_le_bytes().to_vec();
        data.extend(5u64.to_le_bytes());
        data.extend(DELETED.0.to_le_bytes());
        let mut path: Vec<u16> = path.encode_utf16().chain([0]).collect();
        if version == 1 {
            path.resize(260, 0);
        } else {
            data.extend((path.len() as u32).to_le_bytes());
        }
        data.extend(path.into_iter().flat_map(u16::to_le_bytes));
        data
    }

    #[test]
    fn notes_of_all_versions_are_read() {
        for version in [1, 2] {
            let (path, deleted) = read_notes(&notes(version, r"C:\文件\a.txt")).unwrap();
            assert_eq!(path, Path::new(r"C:\文件\a.txt"));
            assert_eq!(deleted, Some(DELETED.1));
        }
    }

    #[test]
    fn broken_notes_are_left_out() {
        let good = notes(2, r"C:\a.txt");
        for size in [0, 7, 20, 27, 30] {
            assert_eq!(read_notes(&good[..size]), None);
        }
        assert_eq!(read_notes(&notes(3, r"C:\a.txt")), None);
        assert_eq!(read_notes(&notes(2, r"C:\..\a.txt")), None);
        assert_eq!(read_notes(&notes(2, "a.txt")), None);
    }

    #[test]
    fn a_bin_has_items_with_notes() {
        let bin = tempfile::tempdir().unwrap();
        let write = |name: &str, data: &[u8]| fs::write(bin.path().join(name), data).unwrap();
        write("$IABC.txt", &notes(2, r"C:\docs\a.txt"));
        write("$RABC.txt", b"hello");
        write("$IDEF", &notes(1, r"C:\docs"));
        fs::create_dir(bin.path().join("$RDEF")).unwrap();
        // One without the item, and one without notes.
        write("$IGHI", &notes(2, r"C:\gone"));
        write("$RJKL", b"lost");
        write("desktop.ini", b"");
        let mut items = list_bin(bin.path()).unwrap();
        items.sort_by(|a, b| a.original.cmp(&b.original));
        let [folder, file] = &items[..] else {
            panic!("{items:?}");
        };
        assert_eq!(
            (&*folder.entry.name, folder.entry.kind),
            ("docs", Kind::Dir)
        );
        assert_eq!(file.original.as_str(), "/C:/docs/a.txt");
        assert_eq!((&*file.entry.name, file.entry.size), ("a.txt", 5));
        assert_eq!(file.place.name(), Some("$RABC.txt"));
    }

    #[test]
    fn the_user_has_a_number() {
        let user = current_user().unwrap();
        assert!(user.to_str().unwrap().starts_with("S-1-5-"), "{user:?}");
        assert!(list().is_ok());
    }
}
