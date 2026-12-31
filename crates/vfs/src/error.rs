use serde::{Deserialize, Serialize};
use std::{fmt, io};

pub type Result<T, E = VfsError> = std::result::Result<T, E>;

/// Why an operation failed, in terms the program can act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    NotFound,
    /// `VfsError::detail` can be [`VfsError::NO_RIGHT_TO_LINK`].
    PermissionDenied,
    AlreadyExists,
    NotEmpty,
    NotADirectory,
    IsADirectory,
    CrossDevice,
    /// `VfsError::shortage` can tell more.
    NoSpace,
    ReadOnly,
    InUse,
    InvalidName,
    Unsupported,
    AuthFailed,
    /// The server's certificate is not trusted. `VfsError::detail` holds its
    /// fingerprint, which the user can choose to accept.
    UntrustedCertificate,
    ConnectionFailed,
    Timeout,
    Cancelled,
    /// A copy is not the same as the original, or the contents of a file make no
    /// sense.
    Damaged,
    /// A kind this version does not know, or none of the above.
    #[serde(other)]
    Other,
}

/// What is known about a place that is full.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shortage {
    /// The folder or server, for people to read.
    pub place: String,
    /// Whether it is the folder for temporary files.
    pub is_temporary: bool,
    /// Whether it is on another computer.
    pub is_server: bool,
    /// How many bytes would have to fit.
    pub needed: Option<u64>,
    /// Whether that is only the most that it can be.
    pub is_most: bool,
    pub free: Option<u64>,
    /// How much of that has to stay free.
    pub kept: Option<u64>,
    /// How much temporary files may take, if that is the reason.
    pub limit: Option<u64>,
}

/// An error from a file system.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VfsError {
    pub kind: ErrorKind,
    /// Explanation from the operating system or server. May be empty.
    #[serde(default)]
    pub message: String,
    /// Machine-readable extra, documented on the kinds that use it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortage: Option<Box<Shortage>>,
    /// How many bytes were done out of how many when reading was
    /// [interrupted](VfsError::INTERRUPTED).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<(u64, u64)>,
}

impl VfsError {
    /// Windows does not let this user create symbolic links anywhere.
    pub const NO_RIGHT_TO_LINK: &str = "no_right_to_link";
    /// The file is only online, and nobody wanted to fetch it.
    pub const ONLINE_ONLY: &str = "online_only";

    pub fn online_only() -> Self {
        Self {
            detail: Some(Self::ONLINE_ONLY.into()),
            ..Self::new(ErrorKind::Other, "the file is only online")
        }
    }

    /// A server or a disk does not take files that are as large as this one, no matter how
    /// much room there is.
    pub const TOO_LARGE: &str = "too_large";

    pub fn too_large(message: impl Into<String>) -> Self {
        Self::other(message).with_detail(Self::TOO_LARGE)
    }

    /// Reading takes long, and whoever does it can decide whether to go on. It is the same as
    /// [`io::ErrorKind::Interrupted`].
    pub const INTERRUPTED: &str = "interrupted";

    /// Somebody wants a place in a packed file, and `done` of the `all` bytes before it are
    /// unpacked. Reading again goes on from there.
    pub fn interrupted(done: u64, all: u64) -> Self {
        Self {
            progress: Some((done, all)),
            ..Self::other("reading takes long").with_detail(Self::INTERRUPTED)
        }
    }

    /// See [`Self::progress`].
    pub fn progress_of(error: &io::Error) -> Option<(u64, u64)> {
        error.get_ref()?.downcast_ref::<Self>()?.progress
    }

    const COPY_FIRST: &str = "copy_first:";

    /// A file has to be copied to this computer before anybody can use it, and nobody
    /// agreed to that yet.
    pub fn copy_first(bytes: u64) -> Self {
        Self {
            detail: Some(format!("{}{bytes}", Self::COPY_FIRST)),
            ..Self::new(ErrorKind::Cancelled, "the file has to be copied first")
        }
    }

    /// How much has to be copied first, if that is the reason.
    pub fn bytes_to_copy(&self) -> Option<u64> {
        let detail = self.detail.as_deref()?;
        detail.strip_prefix(Self::COPY_FIRST)?.parse().ok()
    }

    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            detail: None,
            shortage: None,
            progress: None,
        }
    }

    pub fn other(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Other, message)
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn with_shortage(mut self, shortage: Shortage) -> Self {
        self.shortage = Some(Box::new(shortage));
        self
    }
}

impl From<ErrorKind> for VfsError {
    fn from(kind: ErrorKind) -> Self {
        Self::new(kind, "")
    }
}

impl fmt::Display for VfsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.message.is_empty() {
            write!(f, "{:?}", self.kind)
        } else {
            f.write_str(&self.message)
        }
    }
}

impl std::error::Error for VfsError {}

impl From<io::Error> for VfsError {
    fn from(error: io::Error) -> Self {
        use io::ErrorKind as Io;
        // A VfsError that travelled through an `io::Read` or `io::Write` keeps
        // its original kind.
        if let Some(inner) = error.get_ref().and_then(|e| e.downcast_ref::<VfsError>()) {
            return inner.clone();
        }
        if error.kind() == Io::Interrupted {
            return Self::other("reading takes long").with_detail(Self::INTERRUPTED);
        }
        if error.kind() == Io::FileTooLarge {
            return Self::too_large(error.to_string());
        }
        let kind = match error.kind() {
            Io::NotFound => ErrorKind::NotFound,
            Io::PermissionDenied => ErrorKind::PermissionDenied,
            Io::AlreadyExists => ErrorKind::AlreadyExists,
            Io::DirectoryNotEmpty => ErrorKind::NotEmpty,
            Io::NotADirectory => ErrorKind::NotADirectory,
            Io::IsADirectory => ErrorKind::IsADirectory,
            Io::CrossesDevices => ErrorKind::CrossDevice,
            Io::StorageFull | Io::QuotaExceeded => ErrorKind::NoSpace,
            Io::ReadOnlyFilesystem => ErrorKind::ReadOnly,
            Io::ResourceBusy | Io::ExecutableFileBusy => ErrorKind::InUse,
            Io::InvalidFilename => ErrorKind::InvalidName,
            Io::Unsupported => ErrorKind::Unsupported,
            Io::TimedOut | Io::WouldBlock => ErrorKind::Timeout,
            Io::ConnectionRefused
            | Io::ConnectionReset
            | Io::ConnectionAborted
            | Io::NotConnected
            | Io::BrokenPipe
            | Io::HostUnreachable
            | Io::NetworkUnreachable
            | Io::NetworkDown
            | Io::UnexpectedEof => ErrorKind::ConnectionFailed,
            _ => match error.raw_os_error() {
                // ERROR_SHARING_VIOLATION and ERROR_LOCK_VIOLATION have no
                // counterpart in std.
                #[cfg(windows)]
                Some(32 | 33) => ErrorKind::InUse,
                _ => ErrorKind::Other,
            },
        };
        Self::new(kind, error.to_string())
    }
}

impl From<VfsError> for io::Error {
    fn from(error: VfsError) -> Self {
        if error.detail.as_deref() == Some(VfsError::INTERRUPTED) {
            return match error.progress {
                Some(_) => io::Error::new(io::ErrorKind::Interrupted, error),
                None => io::ErrorKind::Interrupted.into(),
            };
        }
        let kind = match error.kind {
            ErrorKind::NotFound => io::ErrorKind::NotFound,
            ErrorKind::PermissionDenied => io::ErrorKind::PermissionDenied,
            ErrorKind::AlreadyExists => io::ErrorKind::AlreadyExists,
            ErrorKind::Timeout => io::ErrorKind::TimedOut,
            _ => io::ErrorKind::Other,
        };
        io::Error::new(kind, error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_survives_a_trip_through_io_error() {
        let original = VfsError::new(ErrorKind::NoSpace, "disk full");
        let io: io::Error = original.clone().into();
        assert_eq!(VfsError::from(io), original);
    }

    #[test]
    fn whoever_reads_tries_again_after_an_interruption() {
        let error = VfsError::from(io::Error::from(io::ErrorKind::Interrupted));
        // As it travels between the program and its plugins.
        let error = serde_json::to_string(&error).unwrap();
        let error: VfsError = serde_json::from_str(&error).unwrap();
        let error = io::Error::from(error);
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        assert_eq!(VfsError::progress_of(&error), None);
    }

    #[test]
    fn whoever_reads_knows_how_far_it_is() {
        let error = io::Error::from(VfsError::interrupted(3, 10));
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        let error = serde_json::to_string(&VfsError::from(error)).unwrap();
        let error: VfsError = serde_json::from_str(&error).unwrap();
        let error = io::Error::from(error);
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        assert_eq!(VfsError::progress_of(&error), Some((3, 10)));
    }

    #[test]
    fn os_errors_are_classified() {
        let missing = std::fs::read("/definitely/not/here").unwrap_err();
        assert_eq!(VfsError::from(missing).kind, ErrorKind::NotFound);
    }
}
