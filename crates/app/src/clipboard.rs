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

/// Files in the form in which Windows programs give them to each other. Names are
/// in UTF-16.
#[cfg(any(windows, test))]
pub fn drop_files<N: IntoIterator<Item = u16>>(names: impl IntoIterator<Item = N>) -> Vec<u8> {
    // The structure DROPFILES: where the names begin, a place and a flag that do
    // not matter here, and that the names are in UTF-16.
    let header: [u32; 5] = [20, 0, 0, 0, 1];
    let mut data: Vec<u8> = header.into_iter().flat_map(u32::to_le_bytes).collect();
    for name in names {
        data.extend(name.into_iter().chain([0]).flat_map(u16::to_le_bytes));
    }
    data.extend([0, 0]);
    data
}

#[cfg(windows)]
pub mod os {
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
        UI::Shell::{DragQueryFileW, HDROP},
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
            let names = files.iter().map(|file| file.as_os_str().encode_wide());
            let data = super::drop_files(names);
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
            // SAFETY: the handle is valid while the clipboard is open.
            unsafe {
                let drop = GetClipboardData(CF_HDROP.into());
                (!drop.is_null()).then(|| dropped_files(drop))
            }
        }
    }

    /// The opposite of [`super::drop_files`].
    ///
    /// # Safety
    /// This has to be a handle for such data.
    pub unsafe fn dropped_files(drop: HDROP) -> Vec<PathBuf> {
        // SAFETY: the sizes match the buffers.
        unsafe {
            let count = DragQueryFileW(drop, u32::MAX, null_mut(), 0);
            let files = (0..count).map(|index| {
                let length = DragQueryFileW(drop, index, null_mut(), 0);
                let mut name = vec![0; length as usize + 1];
                DragQueryFileW(drop, index, name.as_mut_ptr(), length + 1);
                name.pop();
                PathBuf::from(OsString::from_wide(&name))
            });
            files.collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_listed_for_other_programs() {
        let names = ["C:\\ä", "D:\\文"].map(|name| name.encode_utf16().collect::<Vec<_>>());
        let data = drop_files(names);
        let (header, names) = data.split_at(20);
        // As large as the header, no place, and UTF-16
        assert_eq!(header, [&[20][..], &[0; 15], &[1, 0, 0, 0]].concat());
        let names: Vec<_> = names
            .chunks_exact(2)
            .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
            .collect();
        assert_eq!(
            String::from_utf16(&names).unwrap(),
            "C:\\ä\0D:\\文\0\0",
            "one more zero at the end"
        );
    }
}
