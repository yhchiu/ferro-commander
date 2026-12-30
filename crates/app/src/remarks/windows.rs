//! What Windows Explorer says about files.

use super::{File, Provider, Remarks};
use crate::icons::windows::{Com, Shortcut, is_near};
use std::{
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr::{null, null_mut},
};
use windows::{
    Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{
            BHID_SFUIObject, IQueryInfo, IShellItem,
            PropertiesSystem::{IPropertyDescription, IPropertySystem, PSGetPropertySystem},
            QITIPF_USESLOWTIP, SHCreateItemFromParsingName,
        },
    },
    core::{Interface, PCWSTR, PWSTR, w},
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{
        Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT},
        LookupAccountSidW, OWNER_SECURITY_INFORMATION,
    },
};

/// What the hint knows without asking.
const KNOWN: [PCWSTR; 5] = [
    w!("System.Size"),
    w!("System.DateModified"),
    w!("System.DateCreated"),
    w!("System.DateAccessed"),
    w!("System.FileOwner"),
];

/// What is asked of Explorer, in one thread.
pub struct Explorer {
    /// The titles of lines that are left out, in the language of the system.
    known: Vec<String>,
    _com: Com,
}

impl Explorer {
    pub fn start() -> Self {
        let com = Com::start();
        Self {
            known: KNOWN.into_iter().filter_map(title).collect(),
            _com: com,
        }
    }
}

impl Provider for Explorer {
    fn about(&mut self, file: &File) -> Remarks {
        if !is_near(&file.path) {
            return Remarks::default();
        }
        // Looking for the target of a shortcut can take long, too.
        let is_shortcut = file.path.extension();
        let is_shortcut = is_shortcut.is_some_and(|it| it.eq_ignore_ascii_case("lnk"));
        let is_far = || {
            let shortcut = Shortcut::read(&file.path).unwrap_or_default();
            shortcut.places().any(|place| !is_near(place))
        };
        let text = match file.has_contents && !(is_shortcut && is_far()) {
            true => text(&file.path).unwrap_or_default(),
            false => String::new(),
        };
        Remarks {
            owner: owner(&file.path),
            lines: useful(&text, &self.known),
        }
    }
}

/// The lines without those that only say what is known.
fn useful(text: &str, known: &[String]) -> Vec<String> {
    // These say where words in other directions begin, which nobody sees.
    let text = text.replace(['\u{200E}', '\u{200F}'], "");
    let lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let is_known = |line: &str| {
        known.iter().any(|title| {
            let rest = line.strip_prefix(title.as_str());
            rest.is_some_and(|rest| rest.trim_start().starts_with([':', '：']))
        })
    };
    lines
        .filter(|line| !is_known(line))
        .map(str::to_owned)
        .collect()
}

/// What Windows calls a property of files.
fn title(property: PCWSTR) -> Option<String> {
    let mut system = null_mut();
    // SAFETY: the name ends with zero, and the result is the interface that was asked for.
    unsafe {
        PSGetPropertySystem(&IPropertySystem::IID, &mut system).ok()?;
        let system = IPropertySystem::from_raw(system);
        let property: IPropertyDescription = system.GetPropertyDescriptionByName(property).ok()?;
        taken(property.GetDisplayName().ok()?)
    }
}

/// The text that Explorer shows next to the mouse.
fn text(file: &Path) -> Option<String> {
    let name: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: the name ends with zero.
    unsafe {
        let name = PCWSTR(name.as_ptr());
        let item: IShellItem = SHCreateItemFromParsingName(name, None).ok()?;
        let info: IQueryInfo = item.BindToHandler(None, &BHID_SFUIObject).ok()?;
        // There is time for what has to be read from the file.
        taken(info.GetInfoTip(QITIPF_USESLOWTIP).ok()?)
    }
}

/// A text that belongs to whoever has asked for it.
///
/// # Safety
/// It has to end with zero and to come from the memory of COM, or to be null.
unsafe fn taken(text: PWSTR) -> Option<String> {
    if text.is_null() {
        return None;
    }
    // SAFETY: see above.
    unsafe {
        let result = String::from_utf16_lossy(text.as_wide());
        CoTaskMemFree(Some(text.as_ptr().cast()));
        Some(result)
    }
}

/// Who a file belongs to, like `COMPUTER\name`.
fn owner(file: &Path) -> Option<String> {
    let file: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
    let (mut owner, mut all) = (null_mut(), null_mut());
    let mut texts = [[0_u16; 260]; 2];
    let mut lengths = [260_u32; 2];
    // SAFETY: the name ends with zero, there are places for all results, and the memory is
    // freed after the last use.
    let is_known = unsafe {
        let result = GetNamedSecurityInfoW(
            file.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut all,
        );
        if result != 0 {
            return None;
        }
        let [name, domain] = &mut texts;
        let [name_length, domain_length] = &mut lengths;
        let is_known = LookupAccountSidW(
            null(),
            owner,
            name.as_mut_ptr(),
            name_length,
            domain.as_mut_ptr(),
            domain_length,
            &mut 0,
        );
        LocalFree(all);
        is_known != 0
    };
    let [name, domain] = [0, 1].map(|index| {
        let text = texts[index].split(|&letter| letter == 0).next();
        String::from_utf16_lossy(text.unwrap_or_default())
    });
    match (is_known, domain.is_empty()) {
        (false, _) => None,
        (true, true) => Some(name),
        (true, false) => Some(format!("{domain}\\{name}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};

    fn ask(explorer: &mut Explorer, path: PathBuf) -> Remarks {
        let file = File {
            path,
            has_contents: true,
            size: 0,
            modified: None,
        };
        let remarks = explorer.about(&file);
        println!("{file:?}: {remarks:?}, without {:?}", explorer.known);
        remarks
    }

    #[test]
    fn what_is_known_is_left_out() {
        let known = ["Size", "Date modified"].map(str::to_owned);
        let text = "Item type: Text\r\n\u{200E}Size: 12 bytes\r\nSizes: many\r\n\r\n\
            Date modified: \u{200E}1/\u{200E}2/2026\r\nSize：1\nno title";
        let lines = ["Item type: Text", "Sizes: many", "no title"];
        assert_eq!(useful(text, &known), lines);
        assert_eq!(useful("", &known), [""; 0]);
    }

    #[test]
    fn explorer_tells_about_files() {
        let folder = tempfile::tempdir().unwrap();
        let mut explorer = Explorer::start();
        let place = |name: &str| folder.path().join(name);
        fs::write(place("a.txt"), "some text").unwrap();
        let program = std::env::current_exe().unwrap();
        crate::icons::windows::shortcut(&place("b.lnk"), &program, None, "");

        let remarks = ask(&mut explorer, place("a.txt"));
        assert!(!remarks.owner.unwrap().is_empty());
        for line in &remarks.lines {
            let is_known = |title: &String| line.starts_with(title.as_str());
            assert!(!explorer.known.iter().any(is_known), "{line}");
        }
        ask(&mut explorer, place("b.lnk"));
        // Nobody holds the files after that.
        fs::remove_file(place("a.txt")).unwrap();
        fs::remove_file(place("b.lnk")).unwrap();
        assert_eq!(ask(&mut explorer, place("a.txt")), Remarks::default());

        // Only real ones know much about programs.
        let system = std::env::var_os("SystemRoot").unwrap();
        let remarks = ask(&mut explorer, Path::new(&system).join("explorer.exe"));
        let is_wine = Path::new(&system).join("system32/winecfg.exe").exists();
        assert!(is_wine || !remarks.lines.is_empty(), "{remarks:?}");
        assert!(is_wine || explorer.known.len() == KNOWN.len());
    }

    #[test]
    fn folders_and_other_computers_are_left_alone() {
        let folder = tempfile::tempdir().unwrap();
        let mut explorer = Explorer::start();
        let file = File {
            path: folder.path().to_owned(),
            has_contents: false,
            size: 0,
            modified: None,
        };
        let remarks = explorer.about(&file);
        assert!(
            remarks.owner.is_some() && remarks.lines.is_empty(),
            "{remarks:?}"
        );
        let server = ask(&mut explorer, r"\\server.example\share\a.txt".into());
        assert_eq!(server, Remarks::default());
    }
}
