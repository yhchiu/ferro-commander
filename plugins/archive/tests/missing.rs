//! What happens if the program for an archive is not installed. This is the only test in
//! this file because it changes the environment.

mod common;

use common::plugin;
#[cfg(unix)]
use ferro_plugin::{Answer, Question};
use ferro_plugin::{FileRequest, Nobody, User, host::OpenedFile};
use ferro_vfs::*;
use std::{path::Path, sync::Arc};

fn set(name: &str, path: &Path) {
    // SAFETY: no other thread of this test looks at the environment.
    unsafe { std::env::set_var(name, path) };
}

fn open(path: &Path, file_type: &str, user: &dyn User) -> Result<OpenedFile> {
    let request = FileRequest {
        file_type: file_type.into(),
        ..FileRequest::new(LocalFs::from_native(path))
    };
    OpenedFile::open(plugin(), request, Arc::new(LocalFs), user)
}

/// Installs something when the program is missing.
#[cfg(unix)]
struct Installer<'a>(&'a (dyn Fn(&Question) + Sync));

#[cfg(unix)]
impl User for Installer<'_> {
    fn ask(&self, question: &Question) -> Result<Answer> {
        assert_eq!(question.title.get("en"), "Another program is needed");
        (self.0)(question);
        Ok(Answer::default())
    }
}

#[test]
fn a_missing_program_can_be_installed_and_used_right_away() {
    let nothing = Path::new("");
    set("FERRO_7ZIP", nothing);
    set("FERRO_UNRAR", nothing);
    let folder = tempfile::tempdir().unwrap();
    let archive = folder.path().join("a.rar");
    std::fs::write(&archive, b"Rar!\x1A\x07\x01\0").unwrap();
    for file_type in ["rar", ""] {
        let error = open(&archive, file_type, &Nobody).map(drop).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Unsupported);
        assert!(error.message.contains("not installed"), "{error}");
    }
    // Nobody needs a program for something that is no archive.
    let text = folder.path().join("a.txt");
    std::fs::write(&text, b"text").unwrap();
    let error = open(&text, "", &Nobody).map(drop).unwrap_err();
    assert_eq!(error, ErrorKind::Unsupported.into());
    let image = folder.path().join("a.iso");
    std::fs::write(&image, [0; 40_000]).unwrap();
    let error = open(&image, "others", &Nobody).map(drop).unwrap_err();
    assert!(error.message.contains("7-Zip"), "{error}");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let program = folder.path().join("unrar");
        let script = "#!/bin/sh\n\
            case $1 in\n\
            '') echo 'by Alexander Roshal' ;;\n\
            vt) echo 'Details: RAR 5'; echo; echo '        Name: a.txt'\n\
                echo '        Type: File'; echo '        Size: 6' ;;\n\
            p) echo first ;;\n\
            esac\n";
        let install = |question: &Question| {
            assert!(!question.detail.is_empty());
            std::fs::write(&program, script).unwrap();
            let mode = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(&program, mode).unwrap();
            set("FERRO_UNRAR", &program);
        };
        let fs = open(&archive, "rar", &Installer(&install)).unwrap();
        let read = || {
            let mut found = String::new();
            let mut stream = fs.open_read(&VPath::new("a.txt"), 0)?;
            stream.read_to_string(&mut found)?;
            Ok::<_, VfsError>(found)
        };
        assert_eq!(read().unwrap(), "first\n");
        // The program can go away again.
        std::fs::remove_file(&program).unwrap();
        let error = read().unwrap_err();
        assert!(error.message.contains("cannot start"), "{error}");
    }
}
