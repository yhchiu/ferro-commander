//! Moving local files to the trash of the desktop.

use ferro_vfs::{ErrorKind, Result, VfsError};
use std::path::Path;

#[cfg(unix)]
pub fn trash(path: &Path) -> Result<()> {
    trash::delete(path).map_err(|failure| {
        let message = failure.to_string();
        let kind = match failure {
            trash::Error::CouldNotAccess { .. } => ErrorKind::PermissionDenied,
            trash::Error::FileSystem { source, .. } => VfsError::from(source).kind,
            _ => ErrorKind::Other,
        };
        VfsError::new(kind, message)
    })
}

#[cfg(windows)]
pub fn trash(path: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
        FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW, SHFileOperationW,
    };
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
