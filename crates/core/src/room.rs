//! What there is room for, and where.

use crate::Location;
use ferro_vfs::{Caps, ErrorKind, LocalFs, Shortage, VPath, Vfs, VfsError, names::display};
use std::sync::Arc;

/// The folder where the bytes of something really go. An archive is a file in another place.
fn folder_of(place: &Location) -> (Arc<dyn Vfs>, VPath) {
    let mut folder = (place.fs.clone(), place.path.clone());
    while let Some((around, file)) = folder.0.origin() {
        let above = file.parent().unwrap_or_else(VPath::root);
        folder = (around, above);
    }
    folder
}

/// How much is free, if anybody knows.
pub(crate) fn free(fs: &dyn Vfs, folder: &VPath) -> Option<u64> {
    if !fs.caps().has(Caps::SPACE) {
        return None;
    }
    match fs.space(folder) {
        // Some file systems that are programs do not know their size.
        Ok(space) => (space.total > 0).then_some(space.free),
        Err(error) => {
            log::info!("free space unknown: {error}");
            None
        }
    }
}

/// What is missing if so many bytes, or up to that, have to go to this place. `None` if there
/// is room for them, or if nobody knows.
pub(crate) fn missing(place: &Location, needed: u64, is_most: bool) -> Option<Shortage> {
    let (fs, folder) = folder_of(place);
    let free = free(&*fs, &folder).filter(|free| *free < needed)?;
    if let Some(shortage) = temporary(&*fs, &folder, needed) {
        return Some(Shortage {
            is_most,
            ..shortage
        });
    }
    Some(Shortage {
        needed: Some(needed),
        free: Some(free),
        is_most,
        ..describe(&*fs, &folder)
    })
}

/// The same if that is a folder for a temporary file. These can have a limit of their own.
fn temporary(fs: &dyn Vfs, folder: &VPath, needed: u64) -> Option<Shortage> {
    let room = ferro_temporary::room();
    let folder = fs.native_path(folder)?;
    if !folder.starts_with(room.folder().ok()?) {
        return None;
    }
    let full = room.check(&folder, needed).err()?;
    full.shortage.map(|shortage| *shortage)
}

fn describe(fs: &dyn Vfs, folder: &VPath) -> Shortage {
    let is_server = !fs.caps().has(Caps::LOCAL);
    let place = if is_server {
        format!("{}{}", fs.label(), display(folder.as_str()))
    } else {
        LocalFs::show(folder)
    };
    Shortage {
        place,
        is_server,
        ..Shortage::default()
    }
}

/// Says which disk is full, if whoever noticed it did not know that. `needed` is what was not
/// written yet, if somebody knows, and whether it is only the most that it can be.
pub fn explain(error: VfsError, place: &Location, needed: Option<(u64, bool)>) -> VfsError {
    if error.kind != ErrorKind::NoSpace || error.shortage.is_some() {
        return error;
    }
    let known = needed.and_then(|(needed, is_most)| missing(place, needed, is_most));
    // Something else can be the reason, such as a limit for this user.
    let shortage = known.unwrap_or_else(|| {
        let (fs, folder) = folder_of(place);
        describe(&*fs, &folder)
    });
    error.with_shortage(shortage)
}
