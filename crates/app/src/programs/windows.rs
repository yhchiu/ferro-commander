//! The registry of this computer, and its dialog for programs.

use super::registry::Registry;
use std::{
    io,
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::{ERROR_CANCELLED, ERROR_SUCCESS, HWND},
        Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
            Registry::{
                HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ,
                RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegEnumValueW,
                RegGetValueW, RegOpenKeyExW,
            },
        },
        UI::Shell::{
            OAIF_ALLOW_REGISTRATION, OAIF_EXEC, OAIF_REGISTER_EXT, OPENASINFO, SHOpenWithDialog,
        },
    },
    core::HRESULT,
};

/// Shows the dialog in which the user chooses a program, and opens the file with it.
pub fn ask(file: &Path, window: Option<usize>) -> io::Result<()> {
    let file: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
    let about = OPENASINFO {
        pcszFile: file.as_ptr(),
        pcszClass: null(),
        oaifInFlags: OAIF_ALLOW_REGISTRATION | OAIF_REGISTER_EXT | OAIF_EXEC,
    };
    // A window that is gone by now is no window for the dialog, either.
    let window = window.map_or(null_mut(), |number| number as HWND);
    // SAFETY: the path is NUL-terminated and outlives the call, and the thread is prepared
    // for the parts of the system that the dialog consists of.
    let result = unsafe {
        let is_prepared = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0;
        let result = SHOpenWithDialog(window, &about);
        if is_prepared {
            CoUninitialize();
        }
        result
    };
    match result {
        0.. | CANCELLED => Ok(()),
        _ => Err(io::Error::from_raw_os_error(result)),
    }
}

/// The user has chosen nothing.
const CANCELLED: HRESULT = 0x8007_0000_u32.cast_signed() | ERROR_CANCELLED as i32;

pub struct Real;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Until the first zero.
fn narrow(text: &[u16]) -> String {
    let end = text.iter().position(|&unit| unit == 0);
    String::from_utf16_lossy(&text[..end.unwrap_or(text.len())])
}

fn split(key: &str) -> Option<(HKEY, Vec<u16>)> {
    let (root, rest) = key.split_once('\\')?;
    let root = match root {
        "HKCR" => HKEY_CLASSES_ROOT,
        "HKCU" => HKEY_CURRENT_USER,
        "HKLM" => HKEY_LOCAL_MACHINE,
        _ => return None,
    };
    Some((root, wide(rest)))
}

struct Key(HKEY);

impl Key {
    fn open(key: &str) -> Option<Self> {
        let (root, path) = split(key)?;
        let mut opened = null_mut();
        // SAFETY: the path is NUL-terminated, and there is a place for the result.
        let result = unsafe { RegOpenKeyExW(root, path.as_ptr(), 0, KEY_READ, &mut opened) };
        (result == ERROR_SUCCESS).then_some(Self(opened))
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: it was opened and nobody uses it anymore.
        unsafe { RegCloseKey(self.0) };
    }
}

/// Names that `next` gives for 0, 1, 2 and so on, until it fails.
fn names(mut next: impl FnMut(u32, *mut u16, *mut u32) -> u32) -> Vec<String> {
    /// The system allows no longer ones.
    const LONGEST: usize = 16_384;
    let mut buffer = vec![0; LONGEST];
    let mut names = Vec::new();
    for index in 0.. {
        let mut length = LONGEST as u32;
        if next(index, buffer.as_mut_ptr(), &mut length) != ERROR_SUCCESS {
            break;
        }
        names.push(narrow(&buffer[..length as usize]));
    }
    names
}

impl Registry for Real {
    fn text(&self, key: &str, name: &str) -> Option<String> {
        let (root, path) = split(key)?;
        let name = wide(name);
        // This also stands for texts with variables, which the system fills in.
        let flags = RRF_RT_REG_SZ;
        let mut buffer: Vec<u16> = vec![0; 1024];
        for _ in 0..3 {
            let mut size = (buffer.len() * 2) as u32;
            // SAFETY: the texts are NUL-terminated and `size` is that of the buffer.
            let result = unsafe {
                RegGetValueW(
                    root,
                    path.as_ptr(),
                    name.as_ptr(),
                    flags,
                    null_mut(),
                    buffer.as_mut_ptr().cast(),
                    &mut size,
                )
            };
            if result == ERROR_SUCCESS {
                return Some(narrow(&buffer));
            }
            if (size as usize) <= buffer.len() * 2 {
                return None;
            }
            buffer.resize(size as usize / 2 + 1, 0);
        }
        None
    }

    fn number(&self, key: &str, name: &str) -> Option<u32> {
        let (root, path) = split(key)?;
        let name = wide(name);
        let (mut number, mut size) = (0_u32, 4_u32);
        // SAFETY: the texts are NUL-terminated and `size` is that of the number.
        let result = unsafe {
            RegGetValueW(
                root,
                path.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_DWORD,
                null_mut(),
                (&raw mut number).cast(),
                &mut size,
            )
        };
        (result == ERROR_SUCCESS).then_some(number)
    }

    fn value_names(&self, key: &str) -> Vec<String> {
        let Some(key) = Key::open(key) else {
            return Vec::new();
        };
        names(|index, name, length| {
            // SAFETY: the key is open, and `length` is that of the buffer.
            unsafe {
                RegEnumValueW(
                    key.0,
                    index,
                    name,
                    length,
                    null(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            }
        })
    }

    fn keys(&self, key: &str) -> Vec<String> {
        let Some(key) = Key::open(key) else {
            return Vec::new();
        };
        names(|index, name, length| {
            // SAFETY: the key is open, and `length` is that of the buffer.
            unsafe {
                RegEnumKeyExW(
                    key.0,
                    index,
                    name,
                    length,
                    null(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            }
        })
    }

    fn description(&self, program: &Path) -> Option<String> {
        let path: Vec<u16> = program.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: the path is NUL-terminated.
        let size = unsafe { GetFileVersionInfoSizeW(path.as_ptr(), null_mut()) };
        if size == 0 {
            return None;
        }
        // The information has numbers of four bytes in it.
        let mut data = vec![0u32; (size as usize).div_ceil(4)];
        // SAFETY: the buffer has the size that was asked for.
        let result =
            unsafe { GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr().cast()) };
        if result == 0 {
            return None;
        }
        let find = |name: &str| -> Option<&[u16]> {
            let mut found = null_mut();
            let mut length = 0;
            // SAFETY: the information is complete, and the name is NUL-terminated.
            let result = unsafe {
                VerQueryValueW(
                    data.as_ptr().cast(),
                    wide(name).as_ptr(),
                    &mut found,
                    &mut length,
                )
            };
            if result == 0 || found.is_null() || length == 0 {
                return None;
            }
            // SAFETY: the system found that many units inside of `data`.
            Some(unsafe { std::slice::from_raw_parts(found.cast::<u16>(), length as usize) })
        };
        // The length is in bytes here: language and character set.
        let languages = find(r"\VarFileInfo\Translation").filter(|found| found.len() >= 4)?;
        let (language, set) = (languages[0], languages[1]);
        let name = format!(r"\StringFileInfo\{language:04x}{set:04x}\FileDescription");
        let text = narrow(find(&name)?).trim().to_owned();
        (!text.is_empty()).then_some(text)
    }

    fn exists(&self, program: &Path) -> bool {
        program.is_file()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::programs::{Installed, Provider, registry::offer};

    #[test]
    fn this_computer_has_programs() {
        let version = r"HKCU\Software\Microsoft\Windows\CurrentVersion";
        assert!(!Real.keys(version).is_empty());
        assert_eq!(Real.text(r"HKCR\.no-such-ending", ""), None);
        assert!(Real.keys(r"HKCR\.no-such-ending").is_empty());
        let editor = Real.text(r"HKCR\txtfile\shell\open\command", "").unwrap();
        assert!(editor.to_lowercase().contains("notepad.exe"), "{editor}");
        assert!(!editor.contains("%SystemRoot%"), "{editor}");
        // Which ones these are differs, and those from the store have no line.
        let offer = offer(&Real, "a.txt");
        println!("{offer:#?}");
        assert!(!offer.programs.is_empty());
    }

    #[test]
    fn the_explorer_shows_folders() {
        let offer = Installed.offer_for_folders();
        println!("{offer:#?}");
        let mut lines = offer
            .programs
            .iter()
            .map(|program| program.line.to_lowercase());
        assert!(lines.any(|line| line.contains(r"\explorer.exe")));
        assert_eq!(
            offer
                .programs
                .iter()
                .filter(|program| program.is_usual)
                .count(),
            1
        );
    }

    #[test]
    fn programs_say_what_they_are() {
        let folder = std::env::var("SystemRoot").unwrap();
        let notepad = Path::new(&folder).join("notepad.exe");
        let said = Real.description(&notepad);
        println!("{said:?}");
        assert!(said.is_none_or(|said| !said.contains('\0')));
        assert_eq!(Real.description(Path::new(r"C:\no such file.exe")), None);
    }
}
