//! Translation between the terms of the protocol and those of the program.

use ferro_plugin::vfs::{Entry, ErrorKind, Kind, MetaChange, VfsError};
use smb2::{FileAttributes, pack::FileTime, types::status::NtStatus};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

// Codes that the library has no names for, from MS-ERREF.
const MEDIA_WRITE_PROTECTED: NtStatus = NtStatus(0xC000_00A2);
const OBJECT_PATH_SYNTAX_BAD: NtStatus = NtStatus(0xC000_003B);
const NOT_SAME_DEVICE: NtStatus = NtStatus(0xC000_00D4);

pub fn error(error: smb2::Error) -> VfsError {
    VfsError::new(kind(&error), error.to_string())
}

pub fn kind(error: &smb2::Error) -> ErrorKind {
    use smb2::ErrorKind as Smb;
    match error.status() {
        Some(NtStatus::DIRECTORY_NOT_EMPTY) => ErrorKind::NotEmpty,
        Some(NtStatus::CANNOT_DELETE | MEDIA_WRITE_PROTECTED) => ErrorKind::ReadOnly,
        Some(OBJECT_PATH_SYNTAX_BAD) => ErrorKind::InvalidName,
        Some(NOT_SAME_DEVICE) => ErrorKind::CrossDevice,
        _ => match error.kind() {
            Smb::AuthRequired | Smb::GuestSessionRefused => ErrorKind::AuthFailed,
            Smb::AccessDenied | Smb::SigningRequired => ErrorKind::PermissionDenied,
            Smb::NotFound => ErrorKind::NotFound,
            Smb::AlreadyExists => ErrorKind::AlreadyExists,
            Smb::SharingViolation => ErrorKind::InUse,
            Smb::IsADirectory => ErrorKind::IsADirectory,
            Smb::NotADirectory => ErrorKind::NotADirectory,
            Smb::DiskFull => ErrorKind::NoSpace,
            Smb::InvalidName => ErrorKind::InvalidName,
            Smb::Unsupported => ErrorKind::Unsupported,
            Smb::Cancelled => ErrorKind::Cancelled,
            Smb::TimedOut => ErrorKind::Timeout,
            Smb::ConnectionLost
            | Smb::SessionExpired
            | Smb::Io
            | Smb::HostLookupFailed
            | Smb::DfsTargetUnreachable => ErrorKind::ConnectionFailed,
            _ => ErrorKind::Other,
        },
    }
}

/// Ticks of 100 ns between 1601, where the protocol starts to count, and 1970.
const EPOCH: i64 = 116_444_736_000_000_000;

pub fn to_millis(time: FileTime) -> Option<i64> {
    match time.0 {
        0 => None,
        ticks => Some((i64::try_from(ticks).ok()? - EPOCH).div_euclid(10_000)),
    }
}

pub fn from_millis(millis: i64) -> SystemTime {
    let distance = Duration::from_millis(millis.unsigned_abs());
    if millis >= 0 {
        UNIX_EPOCH + distance
    } else {
        UNIX_EPOCH - distance
    }
}

/// The attributes that a file with those of `old` gets.
pub fn with_marks(old: FileAttributes, change: &MetaChange) -> FileAttributes {
    let marks = [
        (FileAttributes::READONLY, change.readonly),
        (FileAttributes::HIDDEN, change.hidden),
    ];
    let new = marks
        .iter()
        .fold(old.0, |all, (mark, is_set)| match is_set {
            Some(true) => all | mark,
            Some(false) => all & !mark,
            None => all,
        });
    FileAttributes(new)
}

pub struct Item {
    pub name: String,
    pub size: u64,
    pub modified: FileTime,
    pub created: FileTime,
    pub attributes: FileAttributes,
    pub is_directory: bool,
    pub is_link: bool,
}

impl From<Item> for Entry {
    fn from(item: Item) -> Entry {
        let kind = match (item.is_directory, item.is_link) {
            (true, false) => Kind::Dir,
            (true, true) => Kind::LinkToDir,
            (false, false) => Kind::File,
            (false, true) => Kind::LinkToFile,
        };
        let entry = Entry::new(item.name, kind);
        Entry {
            size: if item.is_directory { 0 } else { item.size },
            modified: to_millis(item.modified),
            hidden: entry.hidden || item.attributes.is_hidden(),
            // On folders Windows uses the attribute for something else.
            readonly: !item.is_directory && item.attributes.is_readonly(),
            created: to_millis(item.created),
            attributes: Some(item.attributes.0),
            ..entry
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_leave_other_attributes_alone() {
        let old = FileAttributes(FileAttributes::SYSTEM | FileAttributes::HIDDEN);
        let change = MetaChange {
            readonly: Some(true),
            hidden: Some(false),
            ..MetaChange::default()
        };
        let new = with_marks(old, &change);
        assert_eq!(new.0, FileAttributes::SYSTEM | FileAttributes::READONLY);
        assert_eq!(with_marks(old, &MetaChange::default()), old);
    }

    #[test]
    fn times_convert_both_ways() {
        for millis in [0, 1_234_567_890_123, -86_400_000] {
            let time = FileTime::from_system_time(from_millis(millis));
            assert_eq!(to_millis(time), Some(millis));
        }
        assert_eq!(to_millis(FileTime::ZERO), None);
    }
}
