//! The menu of Windows Explorer.

use super::SystemMenu;
use crate::{clipboard::os::dropped_files, i18n::t, placing};
use std::{
    io,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};
use windows::{
    Win32::{
        Foundation::{E_INVALIDARG, E_NOTIMPL, HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::{
            Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL},
            Ole::{CF_HDROP, OleInitialize, OleUninitialize, ReleaseStgMedium},
        },
        UI::{
            Input::KeyboardAndMouse::{GetKeyState, VIRTUAL_KEY, VK_CONTROL, VK_SHIFT},
            Shell::{
                CMF_EXTENDEDVERBS, CMF_NORMAL, CMIC_MASK_CONTROL_DOWN, CMIC_MASK_PTINVOKE,
                CMIC_MASK_SHIFT_DOWN, CMINVOKECOMMANDINFOEX, Common::ITEMIDLIST, DefSubclassProc,
                IContextMenu, IContextMenu2, IContextMenu3, ILFindLastID, ILFree, IShellFolder,
                RemoveWindowSubclass, SEE_MASK_ASYNCOK, SEE_MASK_UNICODE, SHBindToParent,
                SHGetDesktopFolder, SHParseDisplayName, SetWindowSubclass,
            },
            WindowsAndMessaging::{
                CreatePopupMenu, DestroyMenu, GetCursorPos, HMENU, SW_SHOWNORMAL,
                SetForegroundWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenuEx, WM_DRAWITEM,
                WM_INITMENUPOPUP, WM_MEASUREITEM, WM_MENUCHAR,
            },
        },
    },
    core::{Interface, PCSTR, PCWSTR, Result},
};

/// The numbers for commands. Zero stands for nothing.
const FIRST: u32 = 1;
const LAST: u32 = 0x7fff;

pub struct System;

impl SystemMenu for System {
    fn show(&self, files: &[PathBuf]) -> io::Result<()> {
        let window = placing::window().unwrap_or_default();
        show(files, HWND(window as *mut _)).map_err(|error| match error.code() {
            E_NOTIMPL => io::Error::other(t().only_one_folder),
            _ => error.into(),
        })
    }
}

fn show(files: &[PathBuf], window: HWND) -> Result<()> {
    let _parts = Parts::prepare()?;
    let menu = Menu::new(files, window)?;
    let mut place = POINT::default();
    // SAFETY: there is a place for the result.
    unsafe { GetCursorPos(&mut place)? };
    if let Some(number) = menu.choose(window, place)
        && let Err(error) = menu.run(number, window, place)
    {
        // The command itself has told about problems, and leaving its questions is none.
        log::info!("the command of the system ended early: {error}");
    }
    Ok(())
}

/// The parts of the system that the commands need, such as the clipboard.
struct Parts;

impl Parts {
    fn prepare() -> Result<Self> {
        // The library for windows has also done this before. The calls are counted.
        // SAFETY: this is the thread of the window, and every call that succeeds is
        // followed by the other one.
        unsafe { OleInitialize(None) }.map(|()| Self)
    }
}

impl Drop for Parts {
    fn drop(&mut self) {
        // SAFETY: see above.
        unsafe { OleUninitialize() };
    }
}

/// Where a file is, as Explorer keeps it.
struct Place(*mut ITEMIDLIST);

impl Place {
    fn of(file: &Path) -> Result<Self> {
        let name: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
        let mut place = std::ptr::null_mut();
        // SAFETY: the name is NUL-terminated, and there is a place for the result.
        unsafe { SHParseDisplayName(PCWSTR(name.as_ptr()), None, &mut place, 0, None)? };
        Ok(Self(place))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        // SAFETY: it belongs to this program, and nobody uses it anymore.
        unsafe { ILFree(Some(self.0)) };
    }
}

fn is_down(key: VIRTUAL_KEY) -> bool {
    // The highest bit tells that.
    // SAFETY: takes no pointers.
    unsafe { GetKeyState(key.0.into()) < 0 }
}

/// The files that others get from the shell.
fn names_in(data: &IDataObject) -> Result<Vec<PathBuf>> {
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    // SAFETY: the data has the format that was asked for, and is given back once.
    unsafe {
        let mut medium = data.GetData(&format)?;
        let names = dropped_files(medium.u.hGlobal.0);
        ReleaseStgMedium(&mut medium);
        Ok(names)
    }
}

fn are_same(some: &[PathBuf], others: &[PathBuf]) -> bool {
    // There can be a short name for the same file.
    let is_same = |(one, other): (&PathBuf, &PathBuf)| {
        one == other
            || one
                .canonicalize()
                .ok()
                .is_some_and(|one| other.canonicalize().is_ok_and(|other| one == other))
    };
    some.len() == others.len() && some.iter().zip(others).all(is_same)
}

struct Menu {
    commands: IContextMenu,
    menu: HMENU,
    /// The folder of the first file.
    folder: Vec<u16>,
}

impl Menu {
    fn new(files: &[PathBuf], window: HWND) -> Result<Self> {
        let places = files
            .iter()
            .map(|file| Place::of(file))
            .collect::<Result<Vec<_>>>()?;
        let first = places.first().ok_or(E_INVALIDARG)?;
        let is_one_folder = files.iter().all(|file| file.parent() == files[0].parent());
        // SAFETY: the places outlive what is made of them.
        let commands: IContextMenu = unsafe {
            let (folder, items): (IShellFolder, Vec<*const ITEMIDLIST>) = if is_one_folder {
                let items = places
                    .iter()
                    .map(|place| ILFindLastID(place.0).cast_const());
                (SHBindToParent(first.0, None)?, items.collect())
            } else {
                // Everything is somewhere below it.
                let items = places.iter().map(|place| place.0.cast_const());
                (SHGetDesktopFolder()?, items.collect())
            };
            if !is_one_folder {
                // Not every version understands that, and commands would be for other files.
                let data: IDataObject = folder.GetUIObjectOf(window, &items, None)?;
                if !are_same(&names_in(&data)?, files) {
                    return Err(E_NOTIMPL.into());
                }
            }
            folder.GetUIObjectOf(window, &items, None)?
        };
        let folder = files[0].parent().unwrap_or(&files[0]);
        let result = Self {
            commands,
            // SAFETY: takes nothing.
            menu: unsafe { CreatePopupMenu()? },
            folder: folder.as_os_str().encode_wide().chain([0]).collect(),
        };
        // Explorer also shows more with this key.
        let flags = match is_down(VK_SHIFT) {
            true => CMF_NORMAL | CMF_EXTENDEDVERBS,
            false => CMF_NORMAL,
        };
        // SAFETY: the menu is empty, and belongs to this program.
        let filled = unsafe {
            let commands = &result.commands;
            commands.QueryContextMenu(result.menu, 0, FIRST, LAST, flags)
        };
        filled.ok()?;
        Ok(result)
    }

    /// Lets the user choose a command.
    fn choose(&self, window: HWND, place: POINT) -> Option<u32> {
        let helper = Helper {
            second: self.commands.cast().ok(),
            third: self.commands.cast().ok(),
        };
        let flags = (TPM_RETURNCMD | TPM_RIGHTBUTTON).0;
        // SAFETY: the window belongs to this thread, and the helper outlives the time in
        // which the window knows it.
        let number = unsafe {
            let helper = (&raw const helper) as usize;
            let is_helped = SetWindowSubclass(window, Some(help), 0, helper).as_bool();
            // A click elsewhere would not close the menu of a window in the background.
            let _ = SetForegroundWindow(window);
            let number = TrackPopupMenuEx(self.menu, flags, place.x, place.y, window, None);
            if is_helped {
                let _ = RemoveWindowSubclass(window, Some(help), 0);
            }
            number.0
        };
        u32::try_from(number).ok().filter(|number| *number >= FIRST)
    }

    fn run(&self, number: u32, window: HWND, place: POINT) -> Result<()> {
        // Small numbers in place of a name are those of commands.
        let command = (number - FIRST) as usize;
        let mut mask = SEE_MASK_UNICODE | SEE_MASK_ASYNCOK | CMIC_MASK_PTINVOKE;
        if is_down(VK_SHIFT) {
            mask |= CMIC_MASK_SHIFT_DOWN;
        }
        if is_down(VK_CONTROL) {
            mask |= CMIC_MASK_CONTROL_DOWN;
        }
        let about = CMINVOKECOMMANDINFOEX {
            cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
            fMask: mask,
            hwnd: window,
            lpVerb: PCSTR(command as *const u8),
            lpVerbW: PCWSTR(command as *const u16),
            lpDirectoryW: PCWSTR(self.folder.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ptInvoke: place,
            ..Default::default()
        };
        // SAFETY: the structure has the size that it tells, and outlives the call like the
        // name of the folder.
        unsafe { self.commands.InvokeCommand((&raw const about).cast()) }
    }
}

impl Drop for Menu {
    fn drop(&mut self) {
        // SAFETY: it belongs to this program and is closed.
        let _ = unsafe { DestroyMenu(self.menu) };
    }
}

/// Fills and draws parts of the menu, such as "Send to". Only one of them is asked.
struct Helper {
    second: Option<IContextMenu2>,
    third: Option<IContextMenu3>,
}

/// Leads messages about the menu from the window to its helper.
///
/// # Safety
/// The last value has to be the address of a [`Helper`].
unsafe extern "system" fn help(
    window: HWND,
    message: u32,
    wide: WPARAM,
    long: LPARAM,
    _: usize,
    helper: usize,
) -> LRESULT {
    let is_about_menus = matches!(
        message,
        WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR
    );
    if is_about_menus {
        // SAFETY: see above.
        let helper = unsafe { &*(helper as *const Helper) };
        let mut answer = LRESULT(0);
        // SAFETY: there is a place for the answer.
        let result = match (&helper.third, &helper.second) {
            (Some(third), _) => unsafe {
                third.HandleMenuMsg2(message, wide, long, Some(&mut answer))
            },
            (None, Some(second)) => unsafe { second.HandleMenuMsg(message, wide, long) },
            (None, None) => Err(E_INVALIDARG.into()),
        };
        if result.is_ok() {
            return answer;
        }
    }
    // SAFETY: these are the values that came.
    unsafe { DefSubclassProc(window, message, wide, long) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::os;
    use windows::{
        Win32::UI::{
            Shell::GCS_VERBW,
            WindowsAndMessaging::{GetMenuItemCount, GetMenuItemID},
        },
        core::PSTR,
    };

    /// The names of the commands with their numbers. Submenus have none.
    fn names(menu: &Menu) -> Vec<(String, u32)> {
        // SAFETY: the menu exists, and the name fits into its place.
        unsafe {
            let numbers = (0..GetMenuItemCount(Some(menu.menu)))
                .map(|index| GetMenuItemID(menu.menu, index))
                .filter(|number| (FIRST..=LAST).contains(number));
            let named = numbers.filter_map(|number| {
                let mut name = [0_u16; 256];
                let place = PSTR(name.as_mut_ptr().cast());
                let command = (number - FIRST) as usize;
                let commands = &menu.commands;
                commands
                    .GetCommandString(command, GCS_VERBW, None, place, 255)
                    .ok()?;
                let end = name.iter().position(|&unit| unit == 0)?;
                Some((String::from_utf16_lossy(&name[..end]), number))
            });
            named.collect()
        }
    }

    #[test]
    fn files_have_the_commands_of_the_system() {
        let _parts = Parts::prepare().unwrap();
        let folder = tempfile::tempdir().unwrap();
        // With a long name, not the short one that some systems have for it.
        let folder = plain(&folder.path().canonicalize().unwrap());
        std::fs::create_dir(folder.join("below")).unwrap();
        let files = ["one.txt", "zwei Wörter.txt", "below/檔案.txt"].map(|name| {
            let file = folder.join(name.replace('/', "\\"));
            std::fs::write(&file, "text").unwrap();
            file
        });
        let window = HWND::default();
        // One, several, and in different folders
        for count in 1..=3 {
            let files = &files[..count];
            let menu = Menu::new(files, window).unwrap();
            let names = names(&menu);
            for name in ["cut", "copy", "delete", "properties"] {
                let is_there = names.iter().any(|(known, _)| known == name);
                assert!(is_there, "{name} for {count}: {names:?}");
            }

            let (_, copy) = names.iter().find(|(name, _)| name == "copy").unwrap();
            menu.run(*copy, window, POINT::default()).unwrap();
            assert_eq!(os::System.get().unwrap(), files, "{names:?}");
        }
        os::System.set(&[], false);
        assert!(!are_same(&files[..2], &files[1..]));

        assert!(Menu::new(&[], window).is_err());
        assert!(Menu::new(&[folder.join("gone")], window).is_err());
    }

    /// The path without the prefix for long ones, which Explorer does not understand.
    fn plain(path: &Path) -> PathBuf {
        let path = path.to_str().unwrap();
        path.strip_prefix(r"\\?\").unwrap_or(path).into()
    }
}
