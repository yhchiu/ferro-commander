//! What a plugin written in Rust needs: the [`Plugin`] trait and
//! [`export_plugin!`](crate::export_plugin).

use crate::{ConnectRequest, Info, Manifest, OpenRequest, Request, abi};
use abi::{Buffer, HostTable, PluginTable, Slice, Status};
use ferro_vfs::{ErrorKind, ReadStream, Result, Vfs, VfsError, WriteStream};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    ffi::c_void,
    io::{self, Read, Write},
    marker::PhantomData,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::OnceLock,
};

pub trait Plugin: 'static {
    fn manifest() -> Manifest;

    /// Opens a session. Dropping the returned value closes it.
    fn connect(request: &ConnectRequest) -> Result<Box<dyn Vfs>>;
}

/// Makes a [`Plugin`] available to the program. Use it once, in a library with
/// `crate-type = ["cdylib"]`.
#[macro_export]
macro_rules! export_plugin {
    ($plugin:ty) => {
        /// Entry point called by the host.
        ///
        /// # Safety
        /// `host` must be null or point to a table that is valid forever.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn ferro_plugin_entry(
            host: *const $crate::abi::HostTable,
        ) -> *const $crate::abi::PluginTable {
            // SAFETY: promised by the caller.
            unsafe { $crate::sdk::entry::<$plugin>(host) }
        }
    };
}

/// Implementation of the exported function.
///
/// # Safety
/// `host` must be null or point to a table that is valid forever.
pub unsafe fn entry<P: Plugin>(host: *const HostTable) -> *const PluginTable {
    // SAFETY: promised by the caller.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return std::ptr::null();
    };
    if host.abi_version != abi::ABI_VERSION {
        return std::ptr::null();
    }
    HostLogger::install(host);
    &Exports::<P>::TABLE
}

/// Sends log messages of the plugin to the log of the program.
struct HostLogger(unsafe extern "C" fn(u32, Slice));

impl HostLogger {
    fn install(host: &HostTable) {
        static LOGGER: OnceLock<HostLogger> = OnceLock::new();
        let logger = LOGGER.get_or_init(|| HostLogger(host.log));
        if log::set_logger(logger).is_ok() {
            log::set_max_level(log::LevelFilter::Debug);
        }
    }
}

impl log::Log for HostLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        // Libraries log every packet at lower levels.
        metadata.level() <= log::Level::Info || metadata.target().starts_with("ferro")
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            let message = format!("[{}] {}", record.target(), record.args());
            // SAFETY: the message outlives the call.
            unsafe { (self.0)(record.level() as u32, Slice::new(message.as_bytes())) };
        }
    }

    fn flush(&self) {}
}

enum Stream {
    Read(ReadStream),
    Write(Box<dyn WriteStream>),
}

fn into_buffer(bytes: Vec<u8>) -> Buffer {
    let mut bytes = std::mem::ManuallyDrop::new(bytes);
    Buffer {
        data: bytes.as_mut_ptr(),
        len: bytes.len(),
        capacity: bytes.capacity(),
    }
}

/// Runs the body of an exported function: errors and panics end up in `out`.
///
/// # Safety
/// `out` must be valid for writing.
unsafe fn guard(out: *mut Buffer, body: impl FnOnce() -> Result<()>) -> Status {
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
unsafe fn parse<T: DeserializeOwned>(request: Slice) -> Result<T> {
    // SAFETY: promised by the caller.
    serde_json::from_slice(unsafe { request.as_bytes() })
        .map_err(|error| VfsError::new(ErrorKind::Unsupported, error.to_string()))
}

fn respond(value: &impl Serialize) -> Result<Buffer> {
    serde_json::to_vec(value)
        .map(into_buffer)
        .map_err(|error| VfsError::other(error.to_string()))
}

fn perform(fs: &dyn Vfs, request: Request) -> Result<Buffer> {
    match request {
        Request::Info => respond(&Info {
            label: fs.label(),
            home: fs.home(),
            caps: fs.caps(),
        }),
        Request::List { path } => respond(&fs.list(&path)?),
        Request::Stat { path } => respond(&fs.stat(&path)?),
        Request::Space { path } => respond(&fs.space(&path)?),
        Request::CreateDir { path } => respond(&fs.create_dir(&path)?),
        Request::RemoveFile { path } => respond(&fs.remove_file(&path)?),
        Request::RemoveDir { path } => respond(&fs.remove_dir(&path)?),
        Request::Rename {
            from,
            to,
            overwrite,
        } => respond(&fs.rename(&from, &to, overwrite)?),
        Request::SetMeta { path, change } => respond(&fs.set_meta(&path, &change)?),
        Request::CreateSymlink { path, target } => respond(&fs.create_symlink(&path, &target)?),
        Request::Sync { path } => respond(&fs.sync(&path)?),
    }
}

/// The exported functions for one plugin type. Their contracts are documented
/// on [`PluginTable`]; sessions are `Box<Box<dyn Vfs>>`, streams `Box<Stream>`.
struct Exports<P>(PhantomData<P>);

impl<P: Plugin> Exports<P> {
    const TABLE: PluginTable = PluginTable {
        size: size_of::<PluginTable>() as u32,
        abi_version: abi::ABI_VERSION,
        manifest: Self::manifest,
        connect: Self::connect,
        disconnect: Self::disconnect,
        call: Self::call,
        open: Self::open,
        read: Self::read,
        write: Self::write,
        close: Self::close,
        free: Self::free,
    };

    unsafe extern "C" fn manifest(result: *mut Buffer) -> Status {
        // SAFETY: the host passes a valid result pointer, here and below.
        unsafe {
            guard(result, || {
                result.write(respond(&P::manifest())?);
                Ok(())
            })
        }
    }

    unsafe extern "C" fn connect(
        request: Slice,
        session: *mut *mut c_void,
        error: *mut Buffer,
    ) -> Status {
        // SAFETY: all pointers are valid for the call.
        unsafe {
            guard(error, || {
                let fs: Box<dyn Vfs> = P::connect(&parse(request)?)?;
                session.write(Box::into_raw(Box::new(fs)).cast());
                Ok(())
            })
        }
    }

    unsafe extern "C" fn disconnect(session: *mut c_void) {
        // SAFETY: the host passes each session exactly once.
        let fs = unsafe { Box::from_raw(session.cast::<Box<dyn Vfs>>()) };
        let _ = catch_unwind(AssertUnwindSafe(|| drop(fs)));
    }

    unsafe extern "C" fn call(session: *mut c_void, request: Slice, result: *mut Buffer) -> Status {
        // SAFETY: the session is alive and all pointers are valid for the call.
        unsafe {
            guard(result, || {
                let fs = &*session.cast::<Box<dyn Vfs>>();
                result.write(perform(&**fs, parse(request)?)?);
                Ok(())
            })
        }
    }

    unsafe extern "C" fn open(
        session: *mut c_void,
        request: Slice,
        stream: *mut *mut c_void,
        error: *mut Buffer,
    ) -> Status {
        // SAFETY: as in `call`.
        unsafe {
            guard(error, || {
                let fs = &*session.cast::<Box<dyn Vfs>>();
                let opened = match parse(request)? {
                    OpenRequest::Read { path, offset } => {
                        Stream::Read(fs.open_read(&path, offset)?)
                    }
                    OpenRequest::Write { path, options } => {
                        Stream::Write(fs.open_write(&path, &options)?)
                    }
                };
                stream.write(Box::into_raw(Box::new(opened)).cast());
                Ok(())
            })
        }
    }

    unsafe extern "C" fn read(
        stream: *mut c_void,
        data: *mut u8,
        len: usize,
        done: *mut usize,
        error: *mut Buffer,
    ) -> Status {
        // SAFETY: the stream is alive and used by one thread; the host passes
        // initialised memory.
        unsafe {
            guard(error, || {
                let Stream::Read(reader) = &mut *stream.cast::<Stream>() else {
                    return Err(ErrorKind::Unsupported.into());
                };
                let buffer = std::slice::from_raw_parts_mut(data, len);
                done.write(retry(|| reader.read(buffer))?);
                Ok(())
            })
        }
    }

    unsafe extern "C" fn write(
        stream: *mut c_void,
        data: *const u8,
        len: usize,
        done: *mut usize,
        error: *mut Buffer,
    ) -> Status {
        // SAFETY: as in `read`.
        unsafe {
            guard(error, || {
                let Stream::Write(writer) = &mut *stream.cast::<Stream>() else {
                    return Err(ErrorKind::Unsupported.into());
                };
                let buffer = Slice { data, len }.as_bytes();
                done.write(retry(|| writer.write(buffer))?);
                Ok(())
            })
        }
    }

    unsafe extern "C" fn close(stream: *mut c_void, commit: u8, error: *mut Buffer) -> Status {
        // SAFETY: the host passes each stream exactly once.
        unsafe {
            let stream = Box::from_raw(stream.cast::<Stream>());
            guard(error, || match *stream {
                Stream::Write(writer) if commit != 0 => writer.finish(),
                other => {
                    drop(other);
                    Ok(())
                }
            })
        }
    }

    unsafe extern "C" fn free(buffer: Buffer) {
        if !buffer.data.is_null() {
            // SAFETY: the buffer was made by `into_buffer`.
            drop(unsafe { Vec::from_raw_parts(buffer.data, buffer.len, buffer.capacity) });
        }
    }
}

/// Repeats an operation that a signal interrupted, since the ABI has no way to
/// express that.
fn retry(mut operation: impl FnMut() -> io::Result<usize>) -> Result<usize> {
    loop {
        match operation() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            result => return Ok(result?),
        }
    }
}
