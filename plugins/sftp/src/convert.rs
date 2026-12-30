//! Translation between the terms of the protocol and those of the program.

use ferro_plugin::vfs::{Entry, ErrorKind, Kind, VfsError};
use russh_sftp::{
    client::{error::Error as SftpError, fs::Metadata},
    protocol::StatusCode,
};

pub fn ssh_error(error: russh::Error) -> VfsError {
    use russh::Error;
    let kind = match error {
        Error::IO(error) => return error.into(),
        Error::ConnectionTimeout | Error::KeepaliveTimeout | Error::InactivityTimeout => {
            ErrorKind::Timeout
        }
        Error::Disconnect
        | Error::HUP
        | Error::SendError
        | Error::RecvError
        | Error::NotAuthenticated => ErrorKind::ConnectionFailed,
        Error::NoCommonAlgo { .. } | Error::Version => ErrorKind::Unsupported,
        _ => ErrorKind::Other,
    };
    VfsError::new(kind, error.to_string())
}

pub fn sftp_error(error: SftpError) -> VfsError {
    let kind = match &error {
        SftpError::Status(status) => {
            let kind = match status.status_code {
                StatusCode::NoSuchFile => ErrorKind::NotFound,
                StatusCode::PermissionDenied => ErrorKind::PermissionDenied,
                StatusCode::OpUnsupported => ErrorKind::Unsupported,
                StatusCode::NoConnection | StatusCode::ConnectionLost => {
                    ErrorKind::ConnectionFailed
                }
                _ => ErrorKind::Other,
            };
            return VfsError::new(kind, status.error_message.clone());
        }
        SftpError::Timeout => ErrorKind::Timeout,
        SftpError::IO(_) => ErrorKind::ConnectionFailed,
        _ => ErrorKind::Other,
    };
    VfsError::new(kind, error.to_string())
}

/// Describes an item from its own attributes, not those of what it links to.
pub fn entry(name: String, attributes: &Metadata) -> Entry {
    // The type is in the upper bits.
    let kind = match attributes.permissions.map(|mode| mode & 0o170_000) {
        Some(0o040_000) => Kind::Dir,
        Some(0o120_000) => Kind::LinkToFile,
        Some(0o100_000) | Some(0) | None => Kind::File,
        Some(_) => Kind::Other,
    };
    let mode = attributes.permissions.map(|mode| mode & 0o7777);
    Entry {
        size: match kind {
            Kind::File => attributes.size.unwrap_or_default(),
            _ => 0,
        },
        modified: attributes.mtime.map(|seconds| i64::from(seconds) * 1000),
        readonly: mode.is_some_and(|mode| mode & 0o222 == 0),
        mode,
        accessed: attributes.atime.map(|seconds| i64::from(seconds) * 1000),
        // Only the server knows who has these numbers.
        owner: attributes.uid.map(|id| id.to_string().into()),
        group: attributes.gid.map(|id| id.to_string().into()),
        ..Entry::new(name, kind)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attributes_become_entries() {
        let mut attributes = Metadata {
            size: Some(7),
            permissions: Some(0o100_444),
            mtime: Some(1_600_000_000),
            atime: Some(1_600_000_001),
            uid: Some(1000),
            gid: Some(0),
            ..Metadata::empty()
        };
        let file = entry(".profile".into(), &attributes);
        assert_eq!((file.kind, file.size), (Kind::File, 7));
        assert_eq!(file.modified, Some(1_600_000_000_000));
        assert_eq!(file.mode, Some(0o444));
        assert!(file.readonly && file.hidden);
        assert_eq!(file.accessed, Some(1_600_000_001_000));
        assert_eq!(file.owner.as_deref(), Some("1000"));
        assert_eq!(file.group.as_deref(), Some("0"));
        let kinds = [
            (0o040_755, Kind::Dir),
            (0o120_777, Kind::LinkToFile),
            (0o140_755, Kind::Other),
            (0o020_644, Kind::Other),
        ];
        for (mode, kind) in kinds {
            attributes.permissions = Some(mode);
            let entry = entry("a".into(), &attributes);
            assert_eq!((entry.kind, entry.size), (kind, 0), "{mode:o}");
        }
        let nothing = entry("a".into(), &Metadata::empty());
        assert_eq!((nothing.kind, nothing.modified), (Kind::File, None));
        assert!(!nothing.readonly);
        assert_eq!((nothing.accessed, nothing.owner), (None, None));
    }
}
