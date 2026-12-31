//! Translation between the terms of the protocol and those of the program.

use ferro_plugin::vfs::{Entry, ErrorKind, Kind, Result, VfsError, names};
use nfs_rs::{
    Attr, Nfs3ErrorCode as V3, Nfs3MountErrorCode as MountCode, Nfs4ErrorCode as V4, NfsError,
    ObjRes, PathResolution, PathResolutionStatus as Status, Time,
};

/// Kinds of items, which have the same numbers in all versions.
pub const FOLDER: u32 = 2;
pub const LINK: u32 = 5;

pub fn nfs_error(error: NfsError) -> VfsError {
    let is_lost = error.is_connection_lost();
    let (kind, message) = match error {
        NfsError::Io(error) => {
            let failure = VfsError::from(error);
            (failure.kind, failure.message)
        }
        NfsError::ServerBusy(busy) => return nfs_error(*busy.source),
        NfsError::OperationOutcome(outcome) => return nfs_error(*outcome.source),
        NfsError::StateRecoveryExhausted(error) => return nfs_error(*error.source),
        NfsError::Nfs3(code) => (kind_of_v3(&code), code.to_string()),
        NfsError::Nfs4(code) => (kind_of_v4(&code), code.to_string()),
        NfsError::Mount(code) => {
            let kind = match code {
                MountCode::MNT3ERR_PERM | MountCode::MNT3ERR_ACCES => ErrorKind::PermissionDenied,
                MountCode::MNT3ERR_NOENT => ErrorKind::NotFound,
                MountCode::MNT3ERR_NOTDIR => ErrorKind::NotADirectory,
                MountCode::MNT3ERR_NOTSUPP => ErrorKind::Unsupported,
                _ => ErrorKind::Other,
            };
            (kind, code.to_string())
        }
        NfsError::Unsupported(message) => (ErrorKind::Unsupported, message),
        NfsError::InvalidInput(message) => (ErrorKind::InvalidName, message),
        NfsError::ClientClosed(message) | NfsError::LostOpenState(message) => {
            (ErrorKind::ConnectionFailed, message)
        }
        error => (ErrorKind::Other, error.to_string()),
    };
    let kind = if is_lost {
        ErrorKind::ConnectionFailed
    } else {
        kind
    };
    VfsError::new(kind, message)
}

fn kind_of_v3(code: &V3) -> ErrorKind {
    match code {
        V3::NFS3ERR_NOENT => ErrorKind::NotFound,
        V3::NFS3ERR_PERM | V3::NFS3ERR_ACCES => ErrorKind::PermissionDenied,
        V3::NFS3ERR_EXIST => ErrorKind::AlreadyExists,
        V3::NFS3ERR_XDEV => ErrorKind::CrossDevice,
        V3::NFS3ERR_NOTDIR => ErrorKind::NotADirectory,
        V3::NFS3ERR_ISDIR => ErrorKind::IsADirectory,
        V3::NFS3ERR_NOSPC | V3::NFS3ERR_DQUOT => ErrorKind::NoSpace,
        V3::NFS3ERR_ROFS => ErrorKind::ReadOnly,
        V3::NFS3ERR_NAMETOOLONG => ErrorKind::InvalidName,
        V3::NFS3ERR_NOTEMPTY => ErrorKind::NotEmpty,
        V3::NFS3ERR_NOTSUPP => ErrorKind::Unsupported,
        _ => ErrorKind::Other,
    }
}

fn kind_of_v4(code: &V4) -> ErrorKind {
    match code {
        V4::NFS4ERR_NOENT => ErrorKind::NotFound,
        V4::NFS4ERR_PERM | V4::NFS4ERR_ACCESS | V4::NFS4ERR_WRONGSEC => ErrorKind::PermissionDenied,
        V4::NFS4ERR_EXIST => ErrorKind::AlreadyExists,
        V4::NFS4ERR_XDEV => ErrorKind::CrossDevice,
        V4::NFS4ERR_NOTDIR => ErrorKind::NotADirectory,
        V4::NFS4ERR_ISDIR => ErrorKind::IsADirectory,
        V4::NFS4ERR_NOSPC | V4::NFS4ERR_DQUOT => ErrorKind::NoSpace,
        V4::NFS4ERR_ROFS => ErrorKind::ReadOnly,
        V4::NFS4ERR_NAMETOOLONG | V4::NFS4ERR_BADNAME | V4::NFS4ERR_BADCHAR => {
            ErrorKind::InvalidName
        }
        V4::NFS4ERR_NOTEMPTY => ErrorKind::NotEmpty,
        V4::NFS4ERR_NOTSUPP | V4::NFS4ERR_MINOR_VERS_MISMATCH => ErrorKind::Unsupported,
        _ => ErrorKind::Other,
    }
}

/// Whether the server wants nothing from this computer, rather than refusing one
/// file to a user.
pub fn is_refusal_of_client(error: &NfsError) -> bool {
    match error {
        NfsError::Mount(code) => matches!(code, MountCode::MNT3ERR_PERM | MountCode::MNT3ERR_ACCES),
        NfsError::Nfs4(code) => matches!(code, V4::NFS4ERR_PERM),
        NfsError::OperationOutcome(outcome) => is_refusal_of_client(&outcome.source),
        // The call itself was denied.
        NfsError::Rpc(message) => message.contains("bad status"),
        _ => false,
    }
}

/// Whether the server has lost its place in a list, because items came or went meanwhile.
/// Only the whole list can be asked for again.
pub fn is_list_disturbed(error: &NfsError) -> bool {
    match error {
        NfsError::OperationOutcome(outcome) => is_list_disturbed(&outcome.source),
        // This is how a part without items looks, or one that was there before.
        NfsError::Xdr(_) => true,
        error => error.is_not_found() || error.is_bad_directory_cookie(),
    }
}

/// The item that a path leads to in the end.
pub fn found(resolution: PathResolution) -> Result<ObjRes> {
    let kind = match (resolution.status, resolution.object) {
        (Status::Resolved, Some(object)) => return Ok(object),
        (Status::NotDirectory, _) => ErrorKind::NotADirectory,
        (Status::OutsideMount, _) => ErrorKind::CrossDevice,
        (Status::TooManySymlinks, _) => ErrorKind::Other,
        _ => ErrorKind::NotFound,
    };
    Err(kind.into())
}

/// Numbers that version 4 has for some of the attributes, from RFC 8881.
const OWNER: u32 = 36;
const GROUP: u32 = 37;
const ACCESSED: u32 = 47;

/// Describes an item from its own attributes, not those of what it links to.
pub fn entry(name: String, attributes: &Attr) -> Entry {
    let kind = match attributes.type_ {
        1 => Kind::File,
        FOLDER => Kind::Dir,
        LINK => Kind::LinkToFile,
        _ => Kind::Other,
    };
    let mode = attributes.file_mode & 0o7777;
    // Version 4 has names and may leave things out, version 3 always has numbers.
    let is_there = |number: u32| match attributes.nfs4_attributes {
        Some(there) => there[number as usize / 32] & 1 << (number % 32) != 0,
        None => true,
    };
    let owner = |number, name: &str, id: u32| {
        let name = match name {
            "" => id.to_string().into(),
            name => name.into(),
        };
        is_there(number).then_some(name)
    };
    Entry {
        size: match kind {
            Kind::File => attributes.filesize,
            _ => 0,
        },
        modified: Some(milliseconds(attributes.mtime)),
        readonly: mode & 0o222 == 0,
        mode: Some(mode),
        accessed: is_there(ACCESSED).then_some(milliseconds(attributes.atime)),
        owner: owner(OWNER, &attributes.owner, attributes.uid),
        group: owner(GROUP, &attributes.owner_group, attributes.gid),
        ..Entry::new(name, kind)
    }
}

fn milliseconds(time: Time) -> i64 {
    i64::from(time.seconds) * 1000 + i64::from(time.nseconds / 1_000_000)
}

/// `None` if the protocol has no such time.
pub fn time(milliseconds: i64) -> Option<Time> {
    Some(Time {
        seconds: u32::try_from(milliseconds.div_euclid(1000)).ok()?,
        nseconds: milliseconds.rem_euclid(1000) as u32 * 1_000_000,
    })
}

/// The path as the server expects it.
pub fn remote(path: &str) -> Vec<u8> {
    names::encode(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_survive_both_ways() {
        let time = time(1_234_567_890_123).unwrap();
        let attributes = Attr {
            type_: 1,
            file_mode: 0o100_444,
            filesize: 7,
            mtime: time,
            ..Attr::default()
        };
        let entry = entry("a".into(), &attributes);
        assert_eq!(entry.modified, Some(1_234_567_890_123));
        assert_eq!(
            (entry.kind, entry.size, entry.mode),
            (Kind::File, 7, Some(0o444))
        );
        assert!(entry.readonly);
        assert_eq!(entry.accessed, Some(0));
        assert_eq!(entry.owner.as_deref(), Some("0"));
        assert_eq!(super::time(-1), None);
        assert_eq!(super::time(1 << 50), None);
    }

    #[test]
    fn version_4_has_names_and_may_leave_them_out() {
        let mut attributes = Attr {
            nfs4_attributes: Some([0, 1 << 4 | 1 << 5 | 1 << 15]),
            owner: "alice@files.example".into(),
            owner_group: "100".into(),
            uid: 65_534,
            atime: time(5000).unwrap(),
            ..Attr::default()
        };
        let named = entry("a".into(), &attributes);
        assert_eq!(named.owner.as_deref(), Some("alice@files.example"));
        assert_eq!(named.group.as_deref(), Some("100"));
        assert_eq!(named.accessed, Some(5000));
        attributes = Attr {
            nfs4_attributes: Some([0, 0]),
            ..Attr::default()
        };
        let nothing = entry("a".into(), &attributes);
        assert_eq!((nothing.owner, nothing.group), (None, None));
        assert_eq!(nothing.accessed, None);
    }

    #[test]
    fn refusals_of_clients_are_told_apart() {
        let refusal = NfsError::Mount(MountCode::MNT3ERR_ACCES);
        assert!(is_refusal_of_client(&refusal));
        assert_eq!(nfs_error(refusal).kind, ErrorKind::PermissionDenied);
        let refusal = NfsError::Nfs4(V4::NFS4ERR_ACCESS);
        assert!(!is_refusal_of_client(&refusal));
        assert_eq!(nfs_error(refusal).kind, ErrorKind::PermissionDenied);
    }
}
