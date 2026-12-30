//! Programs can only read files on this computer.

use super::find::{Kind, Program};
use crate::source::File;
use ferro_plugin::{
    User,
    temporary::Folder,
    vfs::{ErrorKind, Result, VPath, Vfs, VfsError, names},
};
use std::{
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

/// The first file of an archive, with the others beside it.
pub struct Local {
    pub path: PathBuf,
    /// What is in there goes away together with this.
    _folder: Option<Folder>,
}

/// The name of every file of an archive, beginning with the first one.
fn parts(around: &dyn Vfs, path: &VPath) -> Result<Vec<VPath>> {
    let (Some(name), Some(folder)) = (path.name(), path.parent()) else {
        return Ok(vec![path.clone()]);
    };
    let wanted = names::first_part(name);
    let wanted = wanted.unwrap_or_else(|| name.to_owned());
    let is_same = |other: &str| other.eq_ignore_ascii_case(&wanted);
    // Single files with these endings have no other parts, but nobody can tell.
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    let ending = ending.to_ascii_lowercase();
    if is_same(name) && !matches!(ending.as_str(), "rar" | "zip" | "001") {
        return Ok(vec![path.clone()]);
    }
    let mut first = None;
    let mut others = Vec::new();
    for entry in around.list(&folder)? {
        if entry.name == wanted || (is_same(&entry.name) && first.is_none()) {
            first = Some(entry.name);
        } else if names::first_part(&entry.name).is_some_and(|first| is_same(&first)) {
            others.push(entry.name);
        }
    }
    let first = first.ok_or_else(|| {
        // The user sees no message for a file that is not found.
        VfsError::new(
            ErrorKind::Damaged,
            format!("the first part, {wanted}, is missing"),
        )
    })?;
    others.insert(0, first);
    Ok(others.iter().map(|name| folder.child(name)).collect())
}

/// Whether a program can be told to read this file.
fn is_plain(path: &Path) -> bool {
    // An asterisk would mean several files.
    path.to_str().is_some_and(|path| !path.contains(['*', '?']))
}

fn copy(source: &mut dyn Read, mut file: impl Write) -> Result<()> {
    let mut buffer = vec![0; 256 << 10];
    loop {
        match source.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(count) => file.write_all(&buffer[..count])?,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error.into()),
        }
    }
}

#[cfg(unix)]
fn link(from: &Path, to: &Path) -> Result<bool> {
    // Whoever starts the program may use a path that depends on the folder.
    let from = std::path::absolute(from)?;
    std::os::unix::fs::symlink(from, to)?;
    Ok(true)
}

#[cfg(not(unix))]
fn link(_: &Path, _: &Path) -> Result<bool> {
    Ok(false)
}

impl Local {
    pub fn new(
        file: &File,
        around: &dyn Vfs,
        path: &VPath,
        program: &Program,
        user: &dyn User,
    ) -> Result<Self> {
        // Files that were cut into pieces are put together, but 7-Zip can do that as well.
        let is_joined = file.is_split() && program.kind != Kind::SevenZip;
        let parts = parts(around, path)?;
        let native: Option<Vec<_>> = parts.iter().map(|part| around.native_path(part)).collect();
        let native = native.filter(|_| !is_joined);
        if let Some(native) = &native
            && native.iter().all(|path| is_plain(path))
        {
            return Ok(Self {
                path: native[0].clone(),
                _folder: None,
            });
        }

        let folder = Folder::new()?;
        let name = parts[0].name().unwrap_or_default();
        let mut stem = name
            .rsplit_once('.')
            .map_or(name.len(), |(stem, _)| stem.len());
        if parts.len() > 1 {
            // `.part1.rar` belongs to the ending.
            let inner = name[..stem].rsplit_once('.');
            let inner = inner.filter(|(_, ending)| ending.to_ascii_lowercase().starts_with("part"));
            stem = inner.map_or(stem, |(stem, _)| stem.len());
        }
        let new_name = |name: &str| {
            let ending = name.get(stem..).unwrap_or_default();
            let is_usual = ending.len() < 20 && ending.bytes().all(|b| b.is_ascii_graphic());
            let ending = ending.replace(['/', '\\', '*', '?', ':'], "_");
            let ending = if is_usual { &*ending } else { "" };
            format!("archive{ending}")
        };
        let first = if is_joined {
            // Only the beginning of the name without the number is of interest.
            let first = "archive.rar";
            user.may_copy(file.len())?;
            folder.expect(file.len())?;
            copy(&mut file.slice(0, file.len()), folder.create(first)?)?;
            first.to_owned()
        } else {
            let mut copied = Vec::new();
            for (index, part) in parts.iter().enumerate() {
                let to = new_name(part.name().unwrap_or_default());
                let native = native.as_ref().map(|native| &native[index]);
                let is_linked = match native {
                    Some(native) => link(native, &folder.path().join(&to))?,
                    None => false,
                };
                if !is_linked {
                    copied.push((part, to));
                }
            }
            let mut size = 0;
            for (part, _) in &copied {
                size += around.stat(part)?.size;
            }
            if size > 0 {
                user.may_copy(size)?;
                folder.expect(size)?;
            }
            for (part, to) in copied {
                copy(&mut around.open_read(part, 0)?, folder.create(&to)?)?;
            }
            new_name(name)
        };
        folder.settle();
        Ok(Self {
            path: folder.path().join(first),
            _folder: Some(folder),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferro_plugin::{
        Nobody,
        vfs::{Caps, Entry, LocalFs, MetaChange, ReadStream, WriteOptions, WriteStream},
    };
    use std::fs;

    /// Files that no other program can see.
    struct Remote;

    impl Vfs for Remote {
        fn label(&self) -> String {
            String::new()
        }

        fn caps(&self) -> Caps {
            Caps::default()
        }

        fn list(&self, dir: &VPath) -> Result<Vec<Entry>> {
            LocalFs.list(dir)
        }

        fn stat(&self, path: &VPath) -> Result<Entry> {
            LocalFs.stat(path)
        }

        fn open_read(&self, path: &VPath, offset: u64) -> Result<ReadStream> {
            LocalFs.open_read(path, offset)
        }

        fn open_write(&self, _: &VPath, _: &WriteOptions) -> Result<Box<dyn WriteStream>> {
            unreachable!()
        }

        fn create_dir(&self, _: &VPath) -> Result<()> {
            unreachable!()
        }

        fn remove_file(&self, _: &VPath) -> Result<()> {
            unreachable!()
        }

        fn remove_dir(&self, _: &VPath) -> Result<()> {
            unreachable!()
        }

        fn rename(&self, _: &VPath, _: &VPath, _: bool) -> Result<()> {
            unreachable!()
        }

        fn set_meta(&self, _: &VPath, _: &MetaChange) -> Result<()> {
            unreachable!()
        }
    }

    fn program(kind: Kind) -> Program {
        Program {
            kind,
            path: PathBuf::new(),
        }
    }

    /// Opens one of these files, and returns what the program finds.
    fn open(files: &[&str], name: &str, is_remote: bool, kind: Kind) -> Result<Vec<String>> {
        let folder = tempfile::tempdir().unwrap();
        for name in files {
            fs::write(folder.path().join(name), name).unwrap();
        }
        let path = LocalFs::from_native(folder.path()).child(name);
        let around: std::sync::Arc<dyn Vfs> = match is_remote {
            true => std::sync::Arc::new(Remote),
            false => std::sync::Arc::new(LocalFs),
        };
        let file = File::new(around.clone(), path.clone())?;
        let local = Local::new(&file, &*around, &path, &program(kind), &Nobody)?;
        let there = local.path.parent().unwrap();
        assert_eq!(there == folder.path(), local._folder.is_none());
        let mut found: Vec<_> = fs::read_dir(there)
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                let text = fs::read_to_string(entry.path()).unwrap();
                let name = entry.file_name().into_string().unwrap();
                format!("{name}={text}")
            })
            .collect();
        found.sort();
        let first = local.path.file_name().unwrap().to_str().unwrap();
        found.insert(0, first.to_owned());
        Ok(found)
    }

    #[test]
    fn files_on_this_computer_stay_where_they_are() {
        let names = ["a.part1.rar", "a.part2.rar", "b.rar"];
        for name in &names[..2] {
            let found = open(&names, name, false, Kind::Unrar).unwrap();
            assert_eq!(found[0], "a.part1.rar");
        }
        let found = open(
            &["a.iso.001", "a.iso.002"],
            "a.iso.001",
            false,
            Kind::SevenZip,
        );
        assert_eq!(found.unwrap()[0], "a.iso.001");
    }

    #[test]
    fn other_files_are_copied_with_all_their_parts() {
        let names = ["é [a].Part01.RAR", "é [a].part02.rar", "é [b].part02.rar"];
        let found = open(&names, names[1], true, Kind::Unrar).unwrap();
        let first = "archive.Part01.RAR=é [a].Part01.RAR";
        let expected = [
            "archive.Part01.RAR",
            first,
            "archive.part02.rar=é [a].part02.rar",
        ];
        assert_eq!(found, expected);
        let names = ["a.r00", "a.r01", "a.rar", "a.rar.txt", "b.r00"];
        let found = open(&names, "a.rar", true, Kind::Unrar).unwrap();
        let expected = [
            "archive.rar",
            "archive.r00=a.r00",
            "archive.r01=a.r01",
            "archive.rar=a.rar",
        ];
        assert_eq!(found, expected);
        let found = open(&["a.b.iso", "a.b.c"], "a.b.iso", true, Kind::SevenZip).unwrap();
        assert_eq!(found, ["archive.iso", "archive.iso=a.b.iso"]);
    }

    #[test]
    fn pieces_are_put_together_for_unrar() {
        let names = ["a.rar.001", "a.rar.002"];
        for is_remote in [false, true] {
            let found = open(&names, names[0], is_remote, Kind::Unrar).unwrap();
            assert_eq!(found, ["archive.rar", "archive.rar=a.rar.001a.rar.002"]);
        }
    }

    #[cfg(unix)]
    #[test]
    fn names_that_mean_something_else_are_avoided() {
        let found = open(&["a*.rar", "ab.rar"], "a*.rar", false, Kind::Unrar).unwrap();
        assert_eq!(found, ["archive.rar", "archive.rar=a*.rar"]);
    }

    #[test]
    fn a_missing_beginning_is_an_error() {
        let error = open(&["a.part2.rar"], "a.part2.rar", false, Kind::Unrar).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Damaged);
        assert!(error.message.contains("a.part1.rar"), "{error}");
    }
}
