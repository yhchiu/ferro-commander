//! Reports about errors of the program itself, for whoever has to fix them.
//!
//! They stay on this computer, and are made to be passed on: they contain no
//! names of files, folders or servers.

use crate::settings::Storage;
use jiff::Timestamp;
use std::{
    any::Any,
    fs,
    io::{self, Write},
    panic,
    path::{Path, PathBuf},
};

/// What the user does not know of yet.
const NEW: &str = "crash-new.txt";
const KNOWN: &str = "crash.txt";
/// An error that comes again and again does not fill the disk.
const MAX_SIZE: u64 = 100_000;

/// Texts of the Rust library that say what is wrong, and where to cut them off
/// because names could follow.
const SAFE: [(&str, &[char]); 9] = [
    ("index out of bounds: the len is ", &[]),
    ("range start index ", &[]),
    ("range end index ", &[]),
    ("slice index starts at ", &[]),
    ("copy_from_slice: source slice length ", &[]),
    ("byte index ", &['`', ';']),
    ("start byte index ", &['`', ';']),
    ("end byte index ", &['`', ';']),
    ("RefCell already ", &[':']),
];

/// Writes a report whenever the program panics, before what happens anyway.
pub fn install(storage: &Storage) {
    let Some(folder) = storage.folder().map(Path::to_owned) else {
        return;
    };
    let usual = panic::take_hook();
    panic::set_hook(Box::new(move |panic| {
        let place = panic.location().map_or_else(String::new, |location| {
            let file = source_file(location.file());
            format!("{file}:{}:{}", location.line(), location.column())
        });
        // There is nobody left to tell that this failed.
        let _ = save(&folder, &report(&place, &message(panic.payload())));
        usual(panic);
    }));
}

/// The reports since the last call, all in one file.
pub fn take(storage: &Storage) -> Option<PathBuf> {
    let folder = storage.folder()?;
    let path = folder.join(KNOWN);
    match fs::rename(folder.join(NEW), &path) {
        Ok(()) => Some(path),
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                log::warn!("cannot rename the report about a crash: {error}");
            }
            None
        }
    }
}

fn save(folder: &Path, report: &str) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let path = folder.join(NEW);
    let mut file = fs::File::options().create(true).append(true).open(path)?;
    if file.metadata()?.len() < MAX_SIZE {
        file.write_all(report.as_bytes())?;
    }
    Ok(())
}

fn report(place: &str, message: &str) -> String {
    use std::env::consts::{ARCH, OS};
    let now = Timestamp::from_second(Timestamp::now().as_second()).unwrap_or_default();
    let thread = std::thread::current();
    format!(
        "Ferro Commander {} for {OS} {ARCH}\n{now}, thread \"{}\"\n{place}\n{message}\n\n",
        env!("CARGO_PKG_VERSION"),
        thread.name().unwrap_or("unnamed"),
    )
}

/// What may be told of the text of a panic. The place in the source says the
/// same anyway, except for the details.
fn message(payload: &(dyn Any + Send)) -> String {
    // This text is part of the program.
    if let Some(text) = payload.downcast_ref::<&'static str>() {
        return (*text).to_owned();
    }
    // And this was put together when it happened.
    let text = payload.downcast_ref::<String>().map_or("", String::as_str);
    let safe = SAFE.iter().find(|(start, _)| text.starts_with(start));
    match safe {
        Some((_, ends)) => {
            let end = text.find(*ends).unwrap_or(text.len());
            text[..end].trim_end().to_owned()
        }
        None => "(No message, because it could contain names.)".to_owned(),
    }
}

/// Shortens the name of a source file, which can start with a folder of the
/// person who built the program, to `crate/src/file.rs`.
fn source_file(path: &str) -> String {
    let path = path.replace('\\', "/");
    let start = match path.rfind("/src/") {
        Some(src) => path[..src].rfind('/'),
        None => path.rfind('/'),
    };
    path[start.map_or(0, |slash| slash + 1)..].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn message_of(work: impl FnOnce()) -> String {
        let result = panic::catch_unwind(panic::AssertUnwindSafe(work));
        message(&*result.unwrap_err())
    }

    #[test]
    fn messages_keep_what_is_safe() {
        let empty: [u8; 0] = [];
        let end = std::hint::black_box(3);
        assert_eq!(message_of(|| panic!("a reason")), "a reason");
        assert_eq!(
            message_of(|| assert_eq!(empty[end], 0)),
            "index out of bounds: the len is 0 but the index is 3"
        );
        assert!(message_of(|| drop(empty[..end].to_vec())).starts_with("range end index 3 "));
        let missing: Option<u8> = std::hint::black_box(None);
        assert!(message_of(|| assert_eq!(missing.unwrap(), 0)).contains("`None`"));
        let cell = RefCell::new(0);
        let _borrowed = cell.borrow_mut();
        assert!(message_of(|| drop(cell.borrow())).contains("already mutably borrowed"));
    }

    #[test]
    fn messages_contain_no_names() {
        let name = std::hint::black_box("秘密.txt");
        let error: Result<(), String> = Err("no /home/someone on nas.example".into());
        for text in [
            message_of(|| panic!("cannot open {name}")),
            message_of(|| error.clone().unwrap()),
            message_of(|| error.clone().expect("a folder")),
            message_of(|| assert_eq!(name, "other")),
            message_of(|| drop(name[1..].to_owned())),
            message_of(|| drop(name[..2].to_owned())),
            message_of(|| drop(name[99..].to_owned())),
            message_of(|| panic::panic_any(7)),
        ] {
            assert!(!text.is_empty());
            for secret in ["秘", "txt", "home", "someone", "nas"] {
                assert!(!text.contains(secret), "{text}");
            }
        }
    }

    #[test]
    fn places_do_not_tell_who_built_the_program() {
        for (path, expected) in [
            ("crates/app/src/ui/jobs.rs", "app/src/ui/jobs.rs"),
            (
                "/home/someone/.cargo/registry/src/index-1/egui-0.34.0/src/a/b.rs",
                "egui-0.34.0/src/a/b.rs",
            ),
            (
                r"C:\Users\someone\.cargo\registry\src\index-1\egui-0.34.0\src\a.rs",
                "egui-0.34.0/src/a.rs",
            ),
            (
                "/rustc/0123/library/core/src/option.rs",
                "core/src/option.rs",
            ),
            ("/home/someone/generated.rs", "generated.rs"),
            ("src/main.rs", "main.rs"),
        ] {
            assert_eq!(source_file(path), expected);
        }
    }

    #[test]
    fn reports_do_not_grow_forever() {
        let folder = tempfile::tempdir().unwrap();
        let storage = Storage::new(folder.path().join("new"));
        assert_eq!(take(&storage), None);
        let report = "x".repeat(MAX_SIZE as usize / 2 + 1);
        for _ in 0..5 {
            save(storage.folder().unwrap(), &report).unwrap();
        }
        let path = take(&storage).unwrap();
        assert_eq!(fs::metadata(path).unwrap().len(), 2 * report.len() as u64);
        assert_eq!(take(&storage), None);
        assert_eq!(take(&Storage::default()), None);
    }
}
