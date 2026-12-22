//! The C ABI between the program and a plugin.
//!
//! A plugin exports one function named [`ENTRY_SYMBOL`] of type [`Entry`]. It
//! receives the services of the host and returns a table of functions, or null
//! if it cannot work with that host.
//!
//! Rules that apply to every function:
//!
//! - Text is UTF-8 and structured data is JSON; the types are in the
//!   crate root ([`crate::Request`] and so on).
//! - A [`Slice`] is only valid during the call.
//! - A [`Buffer`] belongs to the plugin. The host releases it with
//!   [`PluginTable::free`].
//! - A function that fails returns [`ERROR`] and puts a JSON
//!   [`ferro_vfs::VfsError`] into its last parameter.
//! - A session may be used by several threads at once, a stream by one thread
//!   at a time. All streams of a session are closed before it is disconnected.

use std::ffi::c_void;

/// Raised when existing members of the tables change. Appending members does
/// not change it; `size` tells which ones exist.
pub const ABI_VERSION: u32 = 1;

pub const ENTRY_SYMBOL: &str = "ferro_plugin_entry";

pub type Entry = unsafe extern "C" fn(host: *const HostTable) -> *const PluginTable;

pub type Status = i32;
pub const OK: Status = 0;
pub const ERROR: Status = 1;

/// Borrowed bytes.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Slice {
    pub data: *const u8,
    pub len: usize,
}

impl Slice {
    pub fn new(bytes: &[u8]) -> Self {
        Self {
            data: bytes.as_ptr(),
            len: bytes.len(),
        }
    }

    /// # Safety
    /// The slice must describe memory that is valid for `'a`.
    pub unsafe fn as_bytes<'a>(self) -> &'a [u8] {
        if self.len == 0 {
            return &[];
        }
        // SAFETY: promised by the caller.
        unsafe { std::slice::from_raw_parts(self.data, self.len) }
    }
}

/// Bytes allocated by a plugin.
#[repr(C)]
pub struct Buffer {
    pub data: *mut u8,
    pub len: usize,
    /// For the plugin's own use when releasing the memory.
    pub capacity: usize,
}

impl Buffer {
    pub const EMPTY: Buffer = Buffer {
        data: std::ptr::null_mut(),
        len: 0,
        capacity: 0,
    };
}

/// Services the host offers to plugins.
#[repr(C)]
pub struct HostTable {
    /// Size of this table in bytes.
    pub size: u32,
    pub abi_version: u32,
    /// Writes to the program's log. Levels run from 1 (error) to 5 (trace).
    pub log: unsafe extern "C" fn(level: u32, message: Slice),
}

/// Functions a plugin offers to the host.
#[repr(C)]
pub struct PluginTable {
    /// Size of this table in bytes.
    pub size: u32,
    pub abi_version: u32,

    /// Returns a [`crate::Manifest`].
    pub manifest: unsafe extern "C" fn(result: *mut Buffer) -> Status,

    /// Opens a session from a [`crate::ConnectRequest`].
    pub connect: unsafe extern "C" fn(
        request: Slice,
        session: *mut *mut c_void,
        error: *mut Buffer,
    ) -> Status,

    pub disconnect: unsafe extern "C" fn(session: *mut c_void),

    /// Performs a [`crate::Request`] and returns the response documented there.
    pub call:
        unsafe extern "C" fn(session: *mut c_void, request: Slice, result: *mut Buffer) -> Status,

    /// Opens a file as described by a [`crate::OpenRequest`].
    pub open: unsafe extern "C" fn(
        session: *mut c_void,
        request: Slice,
        stream: *mut *mut c_void,
        error: *mut Buffer,
    ) -> Status,

    /// Reads up to `len` bytes. `done` is 0 at the end of the file only.
    pub read: unsafe extern "C" fn(
        stream: *mut c_void,
        data: *mut u8,
        len: usize,
        done: *mut usize,
        error: *mut Buffer,
    ) -> Status,

    /// Writes up to `len` bytes and reports how many were taken.
    pub write: unsafe extern "C" fn(
        stream: *mut c_void,
        data: *const u8,
        len: usize,
        done: *mut usize,
        error: *mut Buffer,
    ) -> Status,

    /// Releases a stream, also if it fails. A written file is complete only if
    /// `commit` was not 0 and this returned [`OK`].
    pub close: unsafe extern "C" fn(stream: *mut c_void, commit: u8, error: *mut Buffer) -> Status,

    pub free: unsafe extern "C" fn(buffer: Buffer),
}
