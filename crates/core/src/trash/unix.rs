//! The trash that the desktops on Linux have in common.

use super::Trashed;
use ferro_vfs::{ErrorKind, Result, VfsError};
use std::path::Path;

fn error(failure: trash::Error) -> VfsError {
    let message = failure.to_string();
    let kind = match failure {
        trash::Error::CouldNotAccess { .. } => ErrorKind::PermissionDenied,
        trash::Error::FileSystem { source, .. } => VfsError::from(source).kind,
        _ => ErrorKind::Other,
    };
    VfsError::new(kind, message)
}

pub fn trash(path: &Path) -> Result<()> {
    trash::delete(path).map_err(error)
}

pub fn list() -> Result<Vec<Trashed>> {
    let items = trash::os_limited::list().map_err(error)?.into_iter();
    let find = |item: trash::TrashItem| {
        // `info/name.trashinfo` is about `files/name`.
        let notes = Path::new(&item.id);
        let place = notes.parent()?.with_file_name("files");
        let place = place.join(notes.file_stem()?);
        let deleted = (item.time_deleted >= 0).then(|| item.time_deleted.saturating_mul(1000));
        Trashed::new(&place, notes.to_owned(), &item.original_path(), deleted)
    };
    Ok(items.filter_map(find).collect())
}

/// The desktops watch the folder.
pub fn has_changed() {}
