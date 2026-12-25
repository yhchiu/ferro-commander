//! What happens if rclone is not installed, or too old. This is the only test in this
//! file because it changes the environment.

use ferro_plugin::{ConnectRequest, Nobody, User, host::LoadedPlugin};
use ferro_vfs::*;
use std::{path::Path, sync::Arc};

fn plugin() -> Arc<LoadedPlugin> {
    use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
    let program = std::env::current_exe().unwrap();
    let library = format!("{DLL_PREFIX}ferro_plugin_rclone{DLL_SUFFIX}");
    // SAFETY: the library was built from this repository.
    unsafe { LoadedPlugin::load(&program.parent().unwrap().join(library)) }.unwrap()
}

fn connect(user: &dyn User) -> VfsError {
    let request = ConnectRequest::default();
    plugin().connect(&request, user).map(drop).unwrap_err()
}

#[test]
fn a_missing_program_can_be_installed_and_used_right_away() {
    let set = |path: &Path| {
        // SAFETY: no other thread of this test looks at the environment.
        unsafe { std::env::set_var("FERRO_RCLONE", path) };
    };
    set(Path::new(""));
    let error = connect(&Nobody);
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert!(error.message.contains("not installed"), "{error}");

    #[cfg(unix)]
    unix::installs_something(set);
}

#[cfg(unix)]
mod unix {
    use super::*;
    use ferro_plugin::{Answer, Question};
    use std::{os::unix::fs::PermissionsExt, sync::Mutex};

    /// Tries again after having done something, until there is nothing left to do.
    type Step<'a> = &'a (dyn Fn(&Question) + Sync);
    struct Installer<'a>(Mutex<Vec<Step<'a>>>);

    impl User for Installer<'_> {
        fn ask(&self, question: &Question) -> Result<Answer> {
            assert!(!question.detail.is_empty());
            match self.0.lock().unwrap().pop() {
                Some(step) => step(question),
                None => return Err(ErrorKind::Cancelled.into()),
            }
            Ok(Answer::default())
        }
    }

    pub fn installs_something(set: impl Fn(&Path) + Sync) {
        let folder = tempfile::tempdir().unwrap();
        let install = |name: &str, script: &str| {
            let program = folder.path().join(name);
            std::fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
            let mode = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(&program, mode).unwrap();
            set(&program);
        };
        let old = |question: &Question| {
            assert_eq!(question.title.get("en"), "rclone is needed");
            install("old", "echo 'rclone v1.60.1-DEV'");
        };
        let user = Installer(Mutex::new(vec![&old]));
        let error = connect(&user);
        assert_eq!(error.kind, ErrorKind::Unsupported);
        assert!(error.message.contains("1.60.1 is too old"), "{error}");

        // One that does not work is there, but says why.
        let new = |question: &Question| {
            assert_eq!(question.title.get("en"), "A newer rclone is needed");
            let text = question.text.get("en");
            assert!(text.contains("1.60.1") && text.contains("1.75.2"), "{text}");
            install(
                "new",
                "case $1 in\n\
                 version) echo 'rclone v1.80.0' ;;\n\
                 *) echo 'CRITICAL: out of order' >&2; exit 1 ;;\n\
                 esac",
            );
        };
        let user = Installer(Mutex::new(vec![&new]));
        let error = connect(&user);
        assert_eq!(error.kind, ErrorKind::Other);
        assert!(error.message.contains("out of order"), "{error}");
    }
}
