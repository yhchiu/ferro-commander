//! Lets the other side of the ABI use a file system of this one.

use crate::{
    Info, OpenRequest, Request,
    abi::{self, Buffer, PluginTable, Slice, Status},
    ffi::{self, guard, parse, respond},
};
use ferro_vfs::{ErrorKind, ReadStream, Result, Vfs, WriteStream};
use std::{
    any::Any,
    ffi::c_void,
    io::{self, Read, Write},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

/// The functions for sessions made by [`open_session`]. The others fail until they
/// are replaced. Their contracts are documented on [`PluginTable`].
pub const TABLE: PluginTable = PluginTable {
    size: size_of::<PluginTable>() as u32,
    abi_version: abi::ABI_VERSION,
    manifest: no_manifest,
    connect: no_connection,
    disconnect,
    call,
    open,
    read,
    write,
    close,
    free: ffi::free,
    connect_asking: None,
    open_file: None,
    make_room: None,
};

/// Whether the other side can be told that reading takes long.
pub(crate) static MAY_INTERRUPT: AtomicBool = AtomicBool::new(false);

/// What a session is on this side. Dropped in this order.
struct Opened {
    fs: Arc<dyn Vfs>,
    _guard: Box<dyn Any + Send + Sync>,
}

/// A handle that the other side gives back to `disconnect` exactly once.
pub fn open_session(fs: Arc<dyn Vfs>) -> *mut c_void {
    open_guarded(fs, ())
}

/// The same, but `guard` is dropped when the session is disconnected.
pub fn open_guarded(fs: Arc<dyn Vfs>, guard: impl Any + Send + Sync) -> *mut c_void {
    let guard = Box::new(guard);
    Box::into_raw(Box::new(Opened { fs, _guard: guard })).cast()
}

enum Stream {
    Read(ReadStream),
    Write(Box<dyn WriteStream>),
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

unsafe extern "C" fn no_manifest(result: *mut Buffer) -> Status {
    // SAFETY: the other side passes a valid pointer, here and below.
    unsafe { guard(result, || Err(ErrorKind::Unsupported.into())) }
}

unsafe extern "C" fn no_connection(_: Slice, _: *mut *mut c_void, error: *mut Buffer) -> Status {
    // SAFETY: promised by the other side.
    unsafe { guard(error, || Err(ErrorKind::Unsupported.into())) }
}

unsafe extern "C" fn disconnect(session: *mut c_void) {
    // SAFETY: each session is passed exactly once.
    let session = unsafe { Box::from_raw(session.cast::<Opened>()) };
    let _ = catch_unwind(AssertUnwindSafe(|| drop(session)));
}

unsafe extern "C" fn call(session: *mut c_void, request: Slice, result: *mut Buffer) -> Status {
    // SAFETY: the session is alive and all pointers are valid for the call.
    unsafe {
        guard(result, || {
            let fs = &(*session.cast::<Opened>()).fs;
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
            let fs = &(*session.cast::<Opened>()).fs;
            let opened = match parse(request)? {
                OpenRequest::Read { path, offset } => Stream::Read(fs.open_read(&path, offset)?),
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
    // SAFETY: the stream is alive and used by one thread; the other side passes
    // initialised memory.
    unsafe {
        guard(error, || {
            let Stream::Read(reader) = &mut *stream.cast::<Stream>() else {
                return Err(ErrorKind::Unsupported.into());
            };
            let buffer = std::slice::from_raw_parts_mut(data, len);
            done.write(match MAY_INTERRUPT.load(Ordering::Relaxed) {
                true => reader.read(buffer)?,
                false => retry(|| reader.read(buffer))?,
            });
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
    // SAFETY: each stream is passed exactly once.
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

/// Repeats an operation that was interrupted, for another side that would take it for an
/// error.
fn retry(mut operation: impl FnMut() -> io::Result<usize>) -> Result<usize> {
    loop {
        match operation() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            result => return Ok(result?),
        }
    }
}
