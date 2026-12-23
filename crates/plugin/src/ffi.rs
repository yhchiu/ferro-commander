//! What both sides of the ABI need to answer calls of the other one.

use crate::abi::{self, Buffer, Slice, Status};
use ferro_vfs::{ErrorKind, Result, VfsError};
use serde::{Serialize, de::DeserializeOwned};
use std::panic::{AssertUnwindSafe, catch_unwind};

pub fn into_buffer(bytes: Vec<u8>) -> Buffer {
    let mut bytes = std::mem::ManuallyDrop::new(bytes);
    Buffer {
        data: bytes.as_mut_ptr(),
        len: bytes.len(),
        capacity: bytes.capacity(),
    }
}

/// Releases a buffer that was made by [`into_buffer`] on the same side.
///
/// # Safety
/// The buffer must be null or made there, and is not used again.
pub unsafe extern "C" fn free(buffer: Buffer) {
    if !buffer.data.is_null() {
        // SAFETY: promised by the caller.
        drop(unsafe { Vec::from_raw_parts(buffer.data, buffer.len, buffer.capacity) });
    }
}

/// Runs the body of an exported function: errors and panics end up in `out`.
///
/// # Safety
/// `out` must be valid for writing.
pub unsafe fn guard(out: *mut Buffer, body: impl FnOnce() -> Result<()>) -> Status {
    let error = match catch_unwind(AssertUnwindSafe(body)) {
        Ok(Ok(())) => return abi::OK,
        Ok(Err(error)) => error,
        Err(panic) => {
            let message = panic
                .downcast_ref::<&str>()
                .map(|text| text.to_string())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_default();
            VfsError::other(format!("the plugin failed unexpectedly: {message}"))
        }
    };
    let json = serde_json::to_vec(&error).unwrap_or_default();
    // SAFETY: promised by the caller.
    unsafe { out.write(into_buffer(json)) };
    abi::ERROR
}

/// # Safety
/// `request` must be valid.
pub unsafe fn parse<T: DeserializeOwned>(request: Slice) -> Result<T> {
    // SAFETY: promised by the caller.
    serde_json::from_slice(unsafe { request.as_bytes() })
        .map_err(|error| VfsError::new(ErrorKind::Unsupported, error.to_string()))
}

pub fn to_json(value: &impl Serialize) -> Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(|error| VfsError::other(error.to_string()))
}

pub fn respond(value: &impl Serialize) -> Result<Buffer> {
    to_json(value).map(into_buffer)
}

type Free = unsafe extern "C" fn(Buffer);

fn take_bytes(free: Free, buffer: Buffer) -> Vec<u8> {
    let slice = Slice {
        data: buffer.data,
        len: buffer.len,
    };
    // SAFETY: the other side filled the buffer, and it is released exactly once.
    unsafe {
        let bytes = if buffer.data.is_null() {
            Vec::new()
        } else {
            slice.as_bytes().to_vec()
        };
        free(buffer);
        bytes
    }
}

/// Turns the outcome of a call into an error if it is one.
pub fn check(free: Free, status: Status, error: Buffer) -> Result<()> {
    if status == abi::OK {
        return Ok(());
    }
    let json = take_bytes(free, error);
    Err(serde_json::from_slice(&json)
        .unwrap_or_else(|_| VfsError::other("the plugin reported an unreadable error")))
}

/// The answer to a call.
pub fn take_result<T: DeserializeOwned>(free: Free, status: Status, result: Buffer) -> Result<T> {
    if status != abi::OK {
        check(free, status, result)?;
        unreachable!("check fails for a status other than OK");
    }
    serde_json::from_slice(&take_bytes(free, result))
        .map_err(|error| VfsError::other(format!("the plugin gave an unreadable answer: {error}")))
}
