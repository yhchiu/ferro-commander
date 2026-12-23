//! Replacing a file on servers that do not rename onto an existing one.

use ferro_plugin::vfs::{ErrorKind, Result, VPath, VfsError};
use std::sync::atomic::{AtomicU32, Ordering};

/// Longest part of the original name to keep in the name of a file that was
/// set aside. Servers limit names to 255 bytes.
const MAX_NAME: usize = 180;

/// What replacing needs a server for.
pub trait Server {
    fn exists(&self, path: &VPath) -> Result<bool>;
    /// Fails if the target exists.
    fn rename(&self, from: &VPath, to: &VPath) -> Result<()>;
    fn remove_file(&self, path: &VPath) -> Result<()>;
}

/// Puts `from` in the place of the existing file `to`.
///
/// The old file only goes away once the new one is in its place. If something
/// fails before, the old file gets its name back.
pub fn replace(server: &impl Server, from: &VPath, to: &VPath) -> Result<()> {
    let old = aside(to);
    if let Err(failure) = rename(server, to, &old) {
        let is_known = !is_connection_lost(&failure) || matches!(server.exists(to), Ok(true));
        return Err(if is_known {
            failure
        } else {
            left_aside(&failure, &old)
        });
    }
    if let Err(failure) = rename(server, from, to) {
        return Err(match rename(server, &old, to) {
            Ok(()) => failure,
            Err(error) => {
                log::error!("cannot rename {old} back to {to}: {error}");
                left_aside(&failure, &old)
            }
        });
    }
    if let Err(error) = server.remove_file(&old) {
        log::warn!("cannot remove {old}, which was replaced: {error}");
    }
    Ok(())
}

/// Renames, and looks what happened if the answer of the server got lost.
fn rename(server: &impl Server, from: &VPath, to: &VPath) -> Result<()> {
    server.rename(from, to).or_else(|failure| {
        let is_done = is_connection_lost(&failure)
            && matches!(server.exists(from), Ok(false))
            && matches!(server.exists(to), Ok(true));
        if is_done { Ok(()) } else { Err(failure) }
    })
}

/// Tells the user where the old file is. The kind of the failure is left out
/// because its usual text could hide that.
fn left_aside(failure: &VfsError, old: &VPath) -> VfsError {
    let name = old.name().unwrap_or_default();
    VfsError::other(format!(
        "{failure}\nThe previous file may now be called \"{name}\"."
    ))
}

/// Whether nobody knows if the server carried out the command.
pub fn is_connection_lost(error: &VfsError) -> bool {
    matches!(error.kind, ErrorKind::ConnectionFailed | ErrorKind::Timeout)
}

/// Name for the old file while it is in the way. It starts with the original
/// one, so that people recognise the file should it ever be left behind.
fn aside(path: &VPath) -> VPath {
    static NUMBER: AtomicU32 = AtomicU32::new(0);
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let name = path.name().unwrap_or_default();
    let name = &name[..name.floor_char_boundary(MAX_NAME)];
    let folder = path.parent().unwrap_or_else(VPath::root);
    folder.child(&format!(
        "{name}.{:x}-{number:x}.ferro-old",
        std::process::id()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::BTreeMap};

    /// How a step goes wrong.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Fault {
        Refused,
        /// The connection breaks before the server hears of it.
        LostBefore,
        /// The server does it, but its answer gets lost.
        LostAfter,
    }

    /// A server with files in one folder whose changes fail as planned.
    struct Fake {
        files: RefCell<BTreeMap<VPath, &'static str>>,
        faults: RefCell<Vec<Option<Fault>>>,
    }

    impl Fake {
        fn new(faults: &[Option<Fault>]) -> Self {
            let files = [("/new", "new"), ("/file", "old")];
            Self {
                files: RefCell::new(files.map(|(name, data)| (VPath::new(name), data)).into()),
                faults: RefCell::new(faults.iter().rev().copied().collect()),
            }
        }

        fn change(&self, work: impl FnOnce() -> Result<()>) -> Result<()> {
            let lost = Err(ErrorKind::ConnectionFailed.into());
            match self.faults.borrow_mut().pop().flatten() {
                None => work(),
                Some(Fault::Refused) => Err(VfsError::other("550 no")),
                Some(Fault::LostBefore) => lost,
                Some(Fault::LostAfter) => work().and(lost),
            }
        }

        fn replace(&self) -> Result<()> {
            replace(self, &VPath::new("/new"), &VPath::new("/file"))
        }

        fn get(&self, name: &str) -> Option<&'static str> {
            self.files.borrow().get(&VPath::new(name)).copied()
        }

        /// Name of the file with these contents.
        fn name_of(&self, wanted: &str) -> String {
            let files = self.files.borrow();
            let found = files.iter().find(|(_, data)| **data == wanted);
            found.unwrap().0.name().unwrap().to_owned()
        }

        fn contents(&self) -> Vec<&'static str> {
            let mut contents: Vec<_> = self.files.borrow().values().copied().collect();
            contents.sort_unstable();
            contents
        }
    }

    impl Server for Fake {
        fn exists(&self, path: &VPath) -> Result<bool> {
            Ok(self.files.borrow().contains_key(path))
        }

        fn rename(&self, from: &VPath, to: &VPath) -> Result<()> {
            self.change(|| {
                let mut files = self.files.borrow_mut();
                if files.contains_key(to) {
                    return Err(ErrorKind::AlreadyExists.into());
                }
                let data = files.remove(from).ok_or(ErrorKind::NotFound)?;
                files.insert(to.clone(), data);
                Ok(())
            })
        }

        fn remove_file(&self, path: &VPath) -> Result<()> {
            self.change(|| {
                let removed = self.files.borrow_mut().remove(path);
                removed.map(|_| ()).ok_or(ErrorKind::NotFound.into())
            })
        }
    }

    const FAULTS: [Fault; 3] = [Fault::Refused, Fault::LostBefore, Fault::LostAfter];

    #[test]
    fn the_new_file_takes_the_place_of_the_old_one() {
        let server = Fake::new(&[]);
        server.replace().unwrap();
        assert_eq!(server.contents(), ["new"]);
        assert_eq!(server.get("/file"), Some("new"));
    }

    #[test]
    fn the_old_file_stays_when_the_new_one_does_not_arrive() {
        for fault in [Fault::Refused, Fault::LostBefore] {
            let server = Fake::new(&[None, Some(fault)]);
            server.replace().unwrap_err();
            assert_eq!(server.get("/file"), Some("old"), "{fault:?}");
            assert_eq!(server.contents(), ["new", "old"], "{fault:?}");
        }
    }

    #[test]
    fn a_lost_answer_is_not_taken_for_a_failure() {
        let server = Fake::new(&[None, Some(Fault::LostAfter)]);
        server.replace().unwrap();
        assert_eq!(server.contents(), ["new"]);
    }

    #[test]
    fn whatever_fails_no_data_gets_lost_unnoticed() {
        let choices = || std::iter::once(None).chain(FAULTS.map(Some));
        for first in choices() {
            for second in choices() {
                for third in choices() {
                    let faults = [first, second, third];
                    let server = Fake::new(&faults);
                    let result = server.replace();
                    assert!(server.contents().contains(&"new"), "{faults:?}");
                    let Err(error) = result else {
                        assert_eq!(server.get("/file"), Some("new"), "{faults:?}");
                        continue;
                    };
                    let old = server.name_of("old");
                    assert!(
                        old == "file" || error.to_string().contains(&old),
                        "{faults:?}: {error}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_message_names_a_file_that_cannot_get_its_name_back() {
        let refused = Some(Fault::Refused);
        let server = Fake::new(&[None, refused, refused]);
        let message = server.replace().unwrap_err().to_string();
        let old = server.name_of("old");
        assert!(old.starts_with("file."), "{old}");
        assert!(message.contains(&old), "{message}");
    }

    #[test]
    fn names_stay_within_the_limits_of_servers() {
        let path = VPath::new(&format!("/folder/{}", "長".repeat(85)));
        let old = aside(&path);
        assert!(old.name().unwrap().len() <= 255);
        assert_eq!(old.parent(), path.parent());
        assert_ne!(old, aside(&path));
    }
}
