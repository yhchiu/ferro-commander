//! The C ABI between the program and a plugin.
//!
//! A plugin exports one function named [`ENTRY_SYMBOL`] of type [`Entry`]. It
//! receives the services of the host and returns a table of functions, or null
//! if it cannot work with that host. The first two members of both tables are the
//! same in all versions.
//!
//! Rules that apply to every function:
//!
//! - Text is UTF-8 and structured data is JSON; the types are in the
//!   crate root ([`crate::Request`] and so on).
//! - A [`Slice`] is only valid during the call.
//! - A [`Buffer`] belongs to the side that made it. The other one releases it with
//!   [`PluginTable::free`] from the same table as the function that returned it.
//! - A function that fails returns [`ERROR`] and puts a JSON
//!   [`ferro_vfs::VfsError`] into its last parameter.
//! - A session may be used by several threads at once, a stream by one thread
//!   at a time. All streams of a session are closed before it is disconnected.
//! - Where the host hands over a file system, it comes as a session of the host with
//!   a [`PluginTable`] for it. The same rules apply with the roles reversed.

use std::{ffi::c_void, mem::offset_of};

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

/// Bytes allocated by the side that returns them.
#[repr(C)]
pub struct Buffer {
    pub data: *mut u8,
    pub len: usize,
    /// For the use of that side when releasing the memory.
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

    /// Returns a [`ferro_vfs::VPath`] on this computer: the folder in which the plugin puts
    /// its temporary files, which only the user can open. Exists since version 1.9.4, and
    /// so does everything after it.
    pub temporary_folder: Option<unsafe extern "C" fn(result: *mut Buffer) -> Status>,

    /// Asks before so many bytes are written to such a folder. They count until
    /// `give_room_back`. With `is_question`, it only says whether they would fit. Fails with
    /// [`ferro_vfs::ErrorKind::NoSpace`].
    pub take_room: Option<
        unsafe extern "C" fn(
            folder: Slice,
            bytes: u64,
            is_question: u8,
            error: *mut Buffer,
        ) -> Status,
    >,

    pub give_room_back: Option<unsafe extern "C" fn(bytes: u64)>,

    /// Releases what the other functions returned.
    pub free: Option<unsafe extern "C" fn(buffer: Buffer)>,

    /// To be called if the system has no memory for so many bytes, before the plugin fails
    /// or ends the program. Works on any thread, and hardly needs memory itself.
    pub memory_missing: Option<unsafe extern "C" fn(bytes: u64)>,
}

impl HostTable {
    /// The size without members that were added later. Those are all optional.
    pub const MIN_SIZE: usize = offset_of!(HostTable, temporary_folder);

    /// Copies the table of a host, which can be an older or newer one. Returns nothing if
    /// the versions do not fit.
    ///
    /// # Safety
    /// `table` must be null or point to a table with the size it claims.
    pub unsafe fn read(table: *const HostTable) -> Option<HostTable> {
        if table.is_null() {
            return None;
        }
        // SAFETY: these members exist in every version.
        let (size, version) = unsafe {
            (
                (&raw const (*table).size).read() as usize,
                (&raw const (*table).abi_version).read(),
            )
        };
        let is_known = size >= Self::MIN_SIZE && version == ABI_VERSION;
        // SAFETY: promised by the caller, and what stays zero is optional.
        is_known.then(|| unsafe { copy(table, size) })
    }
}

/// Returns 0 as long as a plugin has to wait for something.
pub type IsDone = unsafe extern "C" fn(waiting: *mut c_void) -> u8;

/// Lets a plugin ask the user while it opens a session.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct UserTable {
    /// Size of this table in bytes.
    pub size: u32,
    /// To be passed to `ask` and `browse`.
    pub context: *mut c_void,

    /// Shows a [`crate::Question`] and waits for the [`crate::Answer`]. Fails with
    /// [`ferro_vfs::ErrorKind::Cancelled`] if there will be none. The plugin may
    /// call it from any thread, but only until the session is open.
    pub ask:
        unsafe extern "C" fn(context: *mut c_void, question: Slice, result: *mut Buffer) -> Status,

    /// Releases what the other functions returned.
    pub free: unsafe extern "C" fn(buffer: Buffer),

    /// Opens a [`crate::Page`] in the browser of the user. Then calls `is_done` with
    /// `waiting` several times a second, on the same thread, until that returns
    /// something else than 0. Fails with [`ferro_vfs::ErrorKind::Cancelled`] if the
    /// user does not want to wait. May be called when `ask` may. Exists since version
    /// 1.6, and so does everything after it.
    pub browse: Option<
        unsafe extern "C" fn(
            context: *mut c_void,
            page: Slice,
            waiting: *mut c_void,
            is_done: IsDone,
            error: *mut Buffer,
        ) -> Status,
    >,

    /// To be passed to `keep`. Valid until `disconnect` returns, or until opening the
    /// session has failed.
    pub keeper: *mut c_void,

    /// Keeps values that are as secret as passwords, in a JSON object with text for each
    /// key, and adds them to every later request for the same connection. A value stays
    /// until another one takes its place, and is forgotten if that is empty. It can be
    /// called from any thread, as long as the session exists. Missing if nothing can be
    /// kept.
    pub keep: Option<
        unsafe extern "C" fn(keeper: *mut c_void, values: Slice, error: *mut Buffer) -> Status,
    >,
}

impl UserTable {
    /// The size without members that were added later. Those are all optional.
    pub const MIN_SIZE: usize = offset_of!(UserTable, browse);

    /// Copies the table of a host, which can be an older or newer one. There is none if
    /// the host has nobody to ask.
    ///
    /// # Safety
    /// `table` must be null or point to a table with the size it claims.
    pub unsafe fn read(table: *const UserTable) -> Option<UserTable> {
        if table.is_null() {
            return None;
        }
        // SAFETY: this member exists in every version.
        let size = unsafe { (&raw const (*table).size).read() } as usize;
        // SAFETY: promised by the caller, and what stays zero is optional.
        (size >= Self::MIN_SIZE).then(|| unsafe { copy(table, size) })
    }
}

/// Copies as much of a table as there is of it. The rest is zero.
///
/// # Safety
/// `table` must have `size` bytes, and zero must be valid for the members after them.
unsafe fn copy<T>(table: *const T, size: usize) -> T {
    let mut copy = std::mem::MaybeUninit::<T>::zeroed();
    let known = size_of::<T>().min(size);
    // SAFETY: both sides are at least that large, and the rest is up to the caller.
    unsafe {
        std::ptr::copy_nonoverlapping(table.cast::<u8>(), copy.as_mut_ptr().cast(), known);
        copy.assume_init()
    }
}

/// Functions a plugin offers to the host.
#[repr(C)]
#[derive(Clone, Copy)]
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

    /// Reads up to `len` bytes. `done` is 0 at the end of the file only. If it takes long, a
    /// plugin can fail with [`ferro_vfs::VfsError::INTERRUPTED`], and goes on when the host
    /// calls this again. It must not do that if the host is older than version 1.9.4, which
    /// means that there is no [`HostTable::temporary_folder`].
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

    /// Like `connect`, with somebody to ask. Used instead of it if it exists; it
    /// does not in plugins made for version 1.1 and before.
    pub connect_asking: Option<
        unsafe extern "C" fn(
            request: Slice,
            user: *const UserTable,
            session: *mut *mut c_void,
            error: *mut Buffer,
        ) -> Status,
    >,

    /// Opens a session for the contents of a file, from a [`crate::FileRequest`].
    /// Exists since version 1.3, and only if [`crate::Manifest::files`] has anything.
    ///
    /// The file is in the file system `around`, which is a session of the host.
    /// `table` has the functions for it, and is valid as long as the program runs.
    /// `around` belongs to the plugin from now on, which disconnects it as soon as it
    /// does not need it, also if this fails.
    pub open_file: Option<
        unsafe extern "C" fn(
            request: Slice,
            table: *const PluginTable,
            around: *mut c_void,
            user: *const UserTable,
            session: *mut *mut c_void,
            error: *mut Buffer,
        ) -> Status,
    >,

    /// Removes a temporary file that only saves time, and that nobody has used for a while.
    /// Returns 0 if there is none. The host calls this if there is no room for something
    /// else, from any thread, also while this plugin waits for the answer. Exists since
    /// version 1.9.4.
    pub make_room: Option<unsafe extern "C" fn() -> u8>,
}

impl PluginTable {
    /// The size without members that were added later. Those are all optional.
    pub const MIN_SIZE: usize = offset_of!(PluginTable, connect_asking);

    /// Copies the table of a plugin, which can be an older or newer one.
    /// Fails with its version, if it has any, if it cannot be used.
    ///
    /// # Safety
    /// `table` must be null or point to a table with the size it claims.
    pub unsafe fn read(table: *const PluginTable) -> Result<PluginTable, Option<u32>> {
        if table.is_null() {
            return Err(None);
        }
        // SAFETY: these two members exist in every version.
        let (size, version) = unsafe {
            (
                (&raw const (*table).size).read(),
                (&raw const (*table).abi_version).read(),
            )
        };
        if version != ABI_VERSION {
            return Err(Some(version));
        }
        if (size as usize) < Self::MIN_SIZE {
            return Err(None);
        }
        // SAFETY: the table is as large as it says. What stays zero is an optional
        // function, for which that means `None`.
        Ok(unsafe { copy(table, size as usize) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" fn manifest(_: *mut Buffer) -> Status {
        7
    }
    unsafe extern "C" fn connect(_: Slice, _: *mut *mut c_void, _: *mut Buffer) -> Status {
        ERROR
    }
    unsafe extern "C" fn asking(
        _: Slice,
        _: *const UserTable,
        _: *mut *mut c_void,
        _: *mut Buffer,
    ) -> Status {
        ERROR
    }
    unsafe extern "C" fn open_file(
        _: Slice,
        _: *const PluginTable,
        _: *mut c_void,
        _: *const UserTable,
        _: *mut *mut c_void,
        _: *mut Buffer,
    ) -> Status {
        ERROR
    }
    unsafe extern "C" fn disconnect(_: *mut c_void) {}
    unsafe extern "C" fn call(_: *mut c_void, _: Slice, _: *mut Buffer) -> Status {
        ERROR
    }
    unsafe extern "C" fn open(
        _: *mut c_void,
        _: Slice,
        _: *mut *mut c_void,
        _: *mut Buffer,
    ) -> Status {
        ERROR
    }
    unsafe extern "C" fn read(
        _: *mut c_void,
        _: *mut u8,
        _: usize,
        _: *mut usize,
        _: *mut Buffer,
    ) -> Status {
        ERROR
    }
    unsafe extern "C" fn write(
        _: *mut c_void,
        _: *const u8,
        _: usize,
        _: *mut usize,
        _: *mut Buffer,
    ) -> Status {
        ERROR
    }
    unsafe extern "C" fn close(_: *mut c_void, _: u8, _: *mut Buffer) -> Status {
        ERROR
    }
    unsafe extern "C" fn free(_: Buffer) {}
    unsafe extern "C" fn make_room() -> u8 {
        1
    }

    /// Reads a table of which only the first `size` bytes exist.
    fn read_part(
        size: usize,
        claimed: usize,
        abi_version: u32,
    ) -> Result<PluginTable, Option<u32>> {
        let table = PluginTable {
            size: claimed as u32,
            abi_version,
            manifest,
            connect,
            disconnect,
            call,
            open,
            read,
            write,
            close,
            free,
            connect_asking: Some(asking),
            open_file: Some(open_file),
            make_room: Some(make_room),
        };
        // Exactly as large, so that tools for finding wrong reads notice one more.
        let mut memory = vec![0u64; size.div_ceil(8)];
        let len = size.min(size_of::<PluginTable>());
        // SAFETY: both sides have `len` bytes.
        unsafe {
            let from = (&raw const table).cast::<u8>();
            std::ptr::copy_nonoverlapping(from, memory.as_mut_ptr().cast(), len);
            PluginTable::read(memory.as_ptr().cast())
        }
    }

    #[test]
    fn older_and_newer_plugins_are_understood() {
        let (old, now) = (PluginTable::MIN_SIZE, size_of::<PluginTable>());
        assert!(old < now);
        let plugin = read_part(old, old, ABI_VERSION).unwrap();
        assert!(plugin.connect_asking.is_none() && plugin.open_file.is_none());
        // SAFETY: the function ignores its parameter.
        assert_eq!(unsafe { (plugin.manifest)(std::ptr::null_mut()) }, 7);

        // As in version 1.2.
        let part = offset_of!(PluginTable, open_file);
        let plugin = read_part(part, part, ABI_VERSION).unwrap();
        assert!(plugin.connect_asking.is_some() && plugin.open_file.is_none());
        // As in version 1.9.3.
        let part = offset_of!(PluginTable, make_room);
        let plugin = read_part(part, part, ABI_VERSION).unwrap();
        assert!(plugin.open_file.is_some() && plugin.make_room.is_none());

        for size in [now, now + 64] {
            let plugin = read_part(size, size, ABI_VERSION).unwrap();
            assert!(plugin.open_file.is_some() && plugin.make_room.is_some());
        }
        let refusal = |size, version| read_part(now, size, version).err().unwrap();
        assert_eq!(refusal(now, ABI_VERSION + 1), Some(ABI_VERSION + 1));
        assert_eq!(refusal(old - 8, ABI_VERSION), None);
        // SAFETY: null is allowed.
        assert!(unsafe { PluginTable::read(std::ptr::null()) }.is_err());
    }

    #[test]
    fn older_hosts_have_no_room() {
        unsafe extern "C" fn log(_: u32, _: Slice) {}
        unsafe extern "C" fn give_back(_: u64) {}
        let now = size_of::<HostTable>();
        let read = |size: usize, abi_version| {
            let table = HostTable {
                size: size as u32,
                abi_version,
                log,
                temporary_folder: None,
                take_room: None,
                give_room_back: Some(give_back),
                free: Some(free),
                memory_missing: Some(give_back),
            };
            let mut memory = vec![0u64; size.div_ceil(8)];
            // SAFETY: both sides have that many bytes, and the copy says how many.
            unsafe {
                let from = (&raw const table).cast::<u8>();
                let len = size.min(now);
                std::ptr::copy_nonoverlapping(from, memory.as_mut_ptr().cast(), len);
                HostTable::read(memory.as_ptr().cast())
            }
        };
        let old = read(HostTable::MIN_SIZE, ABI_VERSION).unwrap();
        assert!(old.give_room_back.is_none() && old.memory_missing.is_none());
        for size in [now, now + 64] {
            let host = read(size, ABI_VERSION).unwrap();
            assert!(host.give_room_back.is_some() && host.memory_missing.is_some());
        }
        assert!(read(now, ABI_VERSION + 1).is_none());
        // SAFETY: null is allowed.
        assert!(unsafe { HostTable::read(std::ptr::null()) }.is_none());
    }

    #[test]
    fn older_hosts_lack_the_browser() {
        unsafe extern "C" fn ask(_: *mut c_void, _: Slice, _: *mut Buffer) -> Status {
            7
        }
        unsafe extern "C" fn keep(_: *mut c_void, _: Slice, _: *mut Buffer) -> Status {
            8
        }
        let now = size_of::<UserTable>();
        let read = |size: usize| {
            let table = UserTable {
                size: size as u32,
                context: std::ptr::null_mut(),
                ask,
                free,
                browse: None,
                keeper: std::ptr::dangling_mut(),
                keep: Some(keep),
            };
            let mut memory = vec![0u64; size.div_ceil(8)];
            // SAFETY: both sides have that many bytes, and the copy says how many.
            unsafe {
                let from = (&raw const table).cast::<u8>();
                let len = size.min(now);
                std::ptr::copy_nonoverlapping(from, memory.as_mut_ptr().cast(), len);
                UserTable::read(memory.as_ptr().cast())
            }
        };
        let old = read(UserTable::MIN_SIZE).unwrap();
        assert!(old.browse.is_none() && old.keep.is_none() && old.keeper.is_null());
        for size in [now, now + 64] {
            assert!(read(size).unwrap().keep.is_some());
        }
        assert!(read(UserTable::MIN_SIZE - 8).is_none());
        // SAFETY: null is allowed.
        assert!(unsafe { UserTable::read(std::ptr::null()) }.is_none());
    }
}
