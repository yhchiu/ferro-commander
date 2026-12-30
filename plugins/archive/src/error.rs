use ferro_plugin::vfs::{ErrorKind, VfsError};
use std::io;

/// Unpacking fails for two reasons: the file cannot be read, which its file system
/// explains, or its contents make no sense.
pub fn unpacking_failed(error: io::Error) -> io::Error {
    match error.kind() {
        // This is not over yet.
        io::ErrorKind::Interrupted => error,
        _ => explain(error).into(),
    }
}

pub fn needs_password() -> VfsError {
    VfsError::new(
        ErrorKind::AuthFailed,
        "this can only be read with the password",
    )
}

pub fn explain(error: io::Error) -> VfsError {
    let inner = error.get_ref();
    if inner.is_some_and(|inner| inner.is::<VfsError>()) {
        return error.into();
    }
    match error.kind() {
        io::ErrorKind::StorageFull => error.into(),
        io::ErrorKind::OutOfMemory => VfsError::new(
            ErrorKind::Unsupported,
            "unpacking this needs more memory than there is",
        ),
        _ => VfsError::new(ErrorKind::Damaged, error.to_string()),
    }
}
