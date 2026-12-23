//! Files in the clipboard, shared with other file managers where possible.

use ferro_core::Location;
use ferro_vfs::{LocalFs, VPath, Vfs};
use std::{path::PathBuf, sync::Arc};

/// Files that this program put into the clipboard.
pub struct Clip {
    pub from: Arc<dyn Vfs>,
    pub items: Vec<VPath>,
    pub cut: bool,
}

/// What to do for "paste".
pub enum Paste {
    Own { cut: bool },
    Files(Vec<PathBuf>),
}

pub struct Clipboard {
    system: Option<os::System>,
    clip: Option<Clip>,
}

impl Clipboard {
    /// `shared` is whether other programs take part. Tests stay among themselves.
    pub fn new(shared: bool) -> Self {
        Self {
            system: shared.then(os::System::new).flatten(),
            clip: None,
        }
    }

    pub fn set(&mut self, from: Location, items: Vec<VPath>, cut: bool) {
        let native: Option<Vec<_>> = items.iter().map(|item| from.fs.native_path(item)).collect();
        if let Some(system) = &mut self.system {
            system.set(native.as_deref().unwrap_or_default(), cut);
        }
        self.clip = Some(Clip {
            from: from.fs,
            items,
            cut,
        });
    }

    /// Lets go of files on a server that is not connected anymore.
    pub fn forget(&mut self, fs: &Arc<dyn Vfs>) {
        if self.clip.as_ref().is_some_and(|c| Arc::ptr_eq(&c.from, fs)) {
            self.clip = None;
        }
    }

    /// Finds out whether our files are still in the clipboard, or others.
    pub fn paste(&mut self) -> Option<Paste> {
        let others = match &mut self.system {
            Some(system) => system.get().unwrap_or_default(),
            None => Vec::new(),
        };
        if let Some(clip) = &self.clip {
            let own: Option<Vec<_>> = clip
                .items
                .iter()
                .map(|i| clip.from.native_path(i))
                .collect();
            // Files of a server cannot be in the clipboard of the system, so ours
            // count until something else is there.
            let is_ours = match own {
                Some(own) => self.system.is_none() || own == others,
                None => others.is_empty(),
            };
            if is_ours {
                return Some(Paste::Own { cut: clip.cut });
            }
        }
        (!others.is_empty()).then_some(Paste::Files(others))
    }

    /// The files of this program. Those that were cut can be pasted once.
    pub fn take(&mut self) -> Option<Clip> {
        let clip = self.clip.take()?;
        if !clip.cut {
            self.clip = Some(Clip {
                from: clip.from.clone(),
                items: clip.items.clone(),
                cut: false,
            });
        }
        Some(clip)
    }
}

/// Turns paths of the system into what jobs work with. All of one folder.
pub fn from_native(paths: &[PathBuf]) -> Vec<VPath> {
    paths
        .iter()
        .map(|path| LocalFs::from_native(path))
        .collect()
}

#[cfg(not(windows))]
mod os {
    use std::path::PathBuf;

    pub struct System(arboard::Clipboard);

    impl System {
        pub fn new() -> Option<Self> {
            arboard::Clipboard::new()
                .inspect_err(|error| log::warn!("no clipboard: {error}"))
                .ok()
                .map(Self)
        }

        pub fn set(&mut self, files: &[PathBuf], _cut: bool) {
            let result = if files.is_empty() {
                self.0.clear()
            } else {
                self.0.set().file_list(files)
            };
            if let Err(error) = result {
                log::warn!("cannot use the clipboard: {error}");
            }
        }

        pub fn get(&mut self) -> Option<Vec<PathBuf>> {
            self.0.get().file_list().ok()
        }
    }
}

#[cfg(windows)]
mod os {
    //! `arboard` would need functions that Windows 7 does not have.

    use std::{
        ffi::OsString,
        os::windows::ffi::{OsStrExt, OsStringExt},
        path::PathBuf,
        ptr::null_mut,
    };
    use windows_sys::Win32::{
        Foundation::{GlobalFree, HANDLE},
        System::{
            DataExchange::{
                CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard,
                RegisterClipboardFormatW, SetClipboardData,
            },
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            Ole::{CF_HDROP, DROPEFFECT_COPY, DROPEFFECT_MOVE},
        },
        UI::Shell::{DROPFILES, DragQueryFileW},
    };

    pub struct System;

    /// The clipboard, closed at the end.
    struct Session;

    impl Session {
        fn open() -> Option<Self> {
            // Other programs hold it for a moment.
            for _ in 0..10 {
                // SAFETY: takes no pointers.
                if unsafe { OpenClipboard(null_mut()) } != 0 {
                    return Some(Self);
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            None
        }

        fn put(&self, format: u32, data: &[u8]) {
            // SAFETY: the memory is as large as the data, and belongs to the
            // clipboard only if it takes it.
            unsafe {
                let memory = GlobalAlloc(GMEM_MOVEABLE, data.len());
                let target = GlobalLock(memory).cast::<u8>();
                if target.is_null() {
                    return;
                }
                target.copy_from_nonoverlapping(data.as_ptr(), data.len());
                GlobalUnlock(memory);
                if SetClipboardData(format, memory as HANDLE).is_null() {
                    GlobalFree(memory);
                }
            }
        }
    }

    impl Drop for Session {
        fn drop(&mut self) {
            // SAFETY: it is open.
            unsafe { CloseClipboard() };
        }
    }

    impl System {
        pub fn new() -> Option<Self> {
            Some(Self)
        }

        pub fn set(&mut self, files: &[PathBuf], cut: bool) {
            let Some(session) = Session::open() else {
                return;
            };
            // SAFETY: it is open.
            unsafe { EmptyClipboard() };
            if files.is_empty() {
                return;
            }
            // SAFETY: zero is valid for every field.
            let mut header: DROPFILES = unsafe { std::mem::zeroed() };
            header.pFiles = size_of::<DROPFILES>() as u32;
            header.fWide = 1;
            // SAFETY: any structure can be read as bytes, and this one has no
            // padding.
            let mut data = unsafe {
                std::slice::from_raw_parts((&raw const header).cast::<u8>(), size_of_val(&header))
            }
            .to_vec();
            for file in files {
                let name = file.as_os_str().encode_wide().chain([0]);
                data.extend(name.flat_map(u16::to_le_bytes));
            }
            data.extend([0, 0]);
            session.put(CF_HDROP.into(), &data);

            let name: Vec<u16> = "Preferred DropEffect\0".encode_utf16().collect();
            // SAFETY: the name is NUL-terminated and outlives the call.
            let format = unsafe { RegisterClipboardFormatW(name.as_ptr()) };
            let effect = if cut {
                DROPEFFECT_MOVE
            } else {
                DROPEFFECT_COPY
            };
            session.put(format, &effect.to_le_bytes());
        }

        pub fn get(&mut self) -> Option<Vec<PathBuf>> {
            let _session = Session::open()?;
            // SAFETY: the handle is valid while the clipboard is open, and the
            // sizes match the buffers.
            unsafe {
                let drop = GetClipboardData(CF_HDROP.into());
                if drop.is_null() {
                    return None;
                }
                let count = DragQueryFileW(drop, u32::MAX, null_mut(), 0);
                let files = (0..count).map(|index| {
                    let length = DragQueryFileW(drop, index, null_mut(), 0);
                    let mut name = vec![0; length as usize + 1];
                    DragQueryFileW(drop, index, name.as_mut_ptr(), length + 1);
                    name.pop();
                    PathBuf::from(OsString::from_wide(&name))
                });
                Some(files.collect())
            }
        }
    }
}
