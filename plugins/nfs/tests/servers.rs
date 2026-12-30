//! Uses the plugin like the program does, against a real NFS server. Run with
//! `scripts/integration-tests.sh`.

use ferro_plugin::{ConnectRequest, Nobody, host::LoadedPlugin};
use ferro_vfs::*;
use std::{
    io::{Read, Write},
    sync::Arc,
};

fn connect(values: &[(&str, &str)]) -> Result<Arc<dyn Vfs>> {
    use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
    let host = std::env::var("FERRO_TEST_SERVER").expect("run scripts/integration-tests.sh");
    let program = std::env::current_exe().unwrap();
    let library = format!("{DLL_PREFIX}ferro_plugin_nfs{DLL_SUFFIX}");
    // SAFETY: the library was built from this repository.
    let plugin = unsafe { LoadedPlugin::load(&program.parent().unwrap().join(library)) }.unwrap();
    let mut request = ConnectRequest::default();
    for (key, value) in [("host", &*host), ("port", "20490"), ("mount_port", "20491")] {
        request.values.insert(key.into(), value.into());
    }
    for (key, value) in values {
        request.values.insert(key.to_string(), value.to_string());
    }
    plugin.connect(&request, &Nobody)
}

/// The export `strict` refuses ports that ordinary users cannot have.
fn has_low_ports() -> bool {
    #[cfg(unix)]
    let has_them = std::net::TcpListener::bind("127.0.0.1:1019").is_ok();
    #[cfg(not(unix))]
    let has_them = true;
    has_them
}

/// The same export has different paths, as is usual: NFS 4 has a tree of its own.
const VERSIONS: [(&str, &str); 3] = [("4.1", ""), ("4.0", ""), ("3", "/srv/nfs")];

/// Runs a test with every version in a new folder of the export `open`, which has to
/// be empty again in the end.
fn in_folder(name: &str, test: impl Fn(&dyn Vfs, &VPath)) {
    for (version, parent) in VERSIONS {
        let path = format!("{parent}/open");
        let fs = connect(&[("version", version), ("path", &path)]).unwrap();
        assert_eq!(fs.home().as_str(), path);
        let folder = fs.home().child(&format!("{name}-{version}"));
        fs.create_dir(&folder).unwrap();
        test(&*fs, &folder);
        fs.remove_dir(&folder).unwrap();
    }
}

fn write(fs: &dyn Vfs, path: &VPath, mode: WriteMode, data: &[u8]) -> Result<()> {
    let mut stream = fs.open_write(path, &WriteOptions::new(mode))?;
    stream.write_all(data)?;
    stream.finish()
}

fn read(fs: &dyn Vfs, path: &VPath) -> Vec<u8> {
    let mut data = Vec::new();
    let mut stream = fs.open_read(path, 0).unwrap();
    stream.read_to_end(&mut data).unwrap();
    data
}

fn kind<T>(result: Result<T>) -> ErrorKind {
    result.err().expect("it should have failed").kind
}

fn names(fs: &dyn Vfs, dir: &str) -> Vec<String> {
    let entries = fs.list(&VPath::new(dir)).unwrap();
    let mut names: Vec<_> = entries.into_iter().map(|entry| entry.name).collect();
    names.sort();
    names
}

#[test]
#[ignore = "needs servers"]
fn owners_and_the_last_access_come_with_a_list() {
    in_folder("details", |fs, folder| {
        let file = folder.child("a");
        write(fs, &file, WriteMode::CreateNew, b"x").unwrap();
        let entry = fs.list(folder).unwrap().remove(0);
        println!("{entry:?}");
        assert!(entry.owner.is_some() && entry.group.is_some(), "{entry:?}");
        assert!(entry.accessed.unwrap().abs_diff(entry.modified.unwrap()) < 60_000);
        fs.remove_file(&file).unwrap();
    });
}

#[test]
#[ignore = "needs servers"]
fn every_version_keeps_the_promises() {
    in_folder("promises", conformance::check);
}

#[test]
#[ignore = "needs servers"]
fn exports_are_found() {
    let fs = connect(&[]).unwrap();
    assert_eq!(fs.label(), "nfs://127.0.0.1:20490");
    let mut exports = vec!["open", "small", "strict"];
    if !has_low_ports() {
        // The server keeps quiet about it.
        exports.pop();
    }
    assert_eq!(names(&*fs, "/"), exports);
    let refusal = fs.create_dir(&VPath::new("/new"));
    assert!(matches!(
        kind(refusal),
        ErrorKind::ReadOnly | ErrorKind::PermissionDenied
    ));

    let fs = connect(&[("version", "3")]).unwrap();
    assert_eq!(names(&*fs, "/"), ["srv"]);
    assert_eq!(names(&*fs, "/srv/nfs"), ["open", "small", "strict"]);
    let folder = fs.stat(&VPath::new("/srv/nfs")).unwrap();
    assert_eq!((&*folder.name, folder.kind), ("nfs", Kind::Dir));
    let refusal = fs.create_dir(&VPath::new("/srv/new"));
    assert_eq!(kind(refusal), ErrorKind::ReadOnly);
    assert_eq!(kind(fs.list(&VPath::new("/etc"))), ErrorKind::NotFound);

    // The path that only version 3 knows is found without being told the version.
    let fs = connect(&[("path", "/srv/nfs/open")]).unwrap();
    assert_eq!(fs.home().as_str(), "/srv/nfs/open");
    fs.list(&fs.home()).unwrap();
    assert_eq!(kind(connect(&[("path", "/nowhere")])), ErrorKind::NotFound);
    let refusal = connect(&[("port", "1"), ("mount_port", "1")]);
    assert_eq!(kind(refusal), ErrorKind::ConnectionFailed);
}

#[test]
#[ignore = "needs servers"]
fn links_are_made_and_followed() {
    in_folder("links", |fs, folder| {
        let (dir, file) = (folder.child("dir"), folder.child("dir").child("file"));
        fs.create_dir(&dir).unwrap();
        write(fs, &file, WriteMode::CreateNew, b"12345").unwrap();
        let links = [
            ("to-dir", "dir", Kind::LinkToDir),
            ("to-file", "dir/file", Kind::LinkToFile),
            ("to-link", "to-dir", Kind::LinkToDir),
            ("to-nothing", "沒有", Kind::LinkToFile),
            ("to-itself", "to-itself", Kind::LinkToFile),
        ];
        for (name, target, _) in links {
            fs.create_symlink(&folder.child(name), target).unwrap();
        }
        let again = fs.create_symlink(&folder.child("to-dir"), "x");
        assert_eq!(kind(again), ErrorKind::AlreadyExists);
        let listed = fs.list(folder).unwrap();
        for (name, target, kind) in links {
            let entry = listed.iter().find(|entry| entry.name == name).unwrap();
            let found = (entry.kind, entry.link_target.as_deref());
            assert_eq!(found, (kind, Some(target)), "{name}");
            conformance::check_same(entry, fs.stat(&folder.child(name)).unwrap());
        }
        assert_eq!(fs.stat(&folder.child("to-file")).unwrap().size, 5);
        assert_eq!(fs.list(&folder.child("to-link")).unwrap().len(), 1);
        assert_eq!(read(fs, &folder.child("to-link").child("file")), b"12345");
        // Only the links go, not what they lead to.
        for (name, ..) in links {
            fs.remove_file(&folder.child(name)).unwrap();
        }
        assert_eq!(read(fs, &file), b"12345");
        fs.remove_file(&file).unwrap();
        fs.remove_dir(&dir).unwrap();
    });
}

#[test]
#[ignore = "needs servers"]
fn refusals_have_a_reason() {
    in_folder("refusals", |fs, folder| {
        let (dir, file) = (folder.child("dir"), folder.child("file"));
        fs.create_dir(&dir).unwrap();
        write(fs, &file, WriteMode::CreateNew, b"old").unwrap();
        // Version 4 has one request to delete both.
        assert_eq!(kind(fs.remove_file(&dir)), ErrorKind::IsADirectory);
        assert_eq!(kind(fs.remove_dir(&file)), ErrorKind::NotADirectory);
        let overwritten = write(fs, &dir, WriteMode::Overwrite, b"");
        assert_eq!(kind(overwritten), ErrorKind::IsADirectory);
        assert_eq!(kind(fs.create_dir(&file)), ErrorKind::AlreadyExists);
        assert_eq!(kind(fs.list(&file)), ErrorKind::NotADirectory);
        let missing = write(fs, &folder.child("x"), WriteMode::Append, b"");
        assert_eq!(kind(missing), ErrorKind::NotFound);

        let set = |mode, modified| {
            let change = MetaChange {
                mode,
                modified,
                ..MetaChange::default()
            };
            fs.set_meta(&file, &change)
        };
        set(Some(0o440), Some(1_234_567_890_123)).unwrap();
        let entry = fs.stat(&file).unwrap();
        assert_eq!(entry.mode, Some(0o440));
        assert_eq!(entry.modified, Some(1_234_567_890_123));
        assert_eq!(kind(set(None, Some(-1000))), ErrorKind::Unsupported);
        fs.remove_file(&file).unwrap();
        fs.remove_dir(&dir).unwrap();
    });
}

#[test]
#[ignore = "needs servers"]
fn the_user_is_who_the_form_says() {
    let owner = connect(&[("path", "/open"), ("uid", "4711"), ("gid", "4712")]).unwrap();
    let file = VPath::new("/open/private");
    write(&*owner, &file, WriteMode::CreateNew, b"secret").unwrap();
    let change = MetaChange {
        mode: Some(0o600),
        ..MetaChange::default()
    };
    owner.set_meta(&file, &change).unwrap();
    assert_eq!(read(&*owner, &file), b"secret");
    let other = connect(&[("path", "/open"), ("uid", "4713"), ("gid", "4713")]).unwrap();
    assert_eq!(kind(other.open_read(&file, 0)), ErrorKind::PermissionDenied);
    owner.remove_file(&file).unwrap();
}

#[test]
#[ignore = "needs servers"]
fn a_full_disk_and_another_disk_are_noticed() {
    for (version, parent) in VERSIONS {
        let fs = connect(&[("version", version)]).unwrap();
        let place = |path: &str| VPath::new(&format!("{parent}/{path}-{version}"));
        let small = place("small/file");
        let space = fs.space(&small.parent().unwrap()).unwrap();
        assert_eq!(space.total, 4 << 20, "{version}");
        let open = fs.space(&place("open/file").parent().unwrap()).unwrap();
        assert!(open.total > space.total);
        assert_eq!(kind(fs.space(&VPath::root())), ErrorKind::Unsupported);
        let result = write(&*fs, &small, WriteMode::CreateNew, &vec![1; 6 << 20]);
        assert_eq!(kind(result), ErrorKind::NoSpace, "{version}");
        for overwrite in [false, true] {
            let moved = fs.rename(&small, &place("open/file"), overwrite);
            assert_eq!(kind(moved), ErrorKind::CrossDevice, "{version}");
        }
        fs.remove_file(&small).unwrap();
    }
}

#[test]
#[ignore = "needs servers"]
fn low_ports_are_used_if_possible() {
    let result = connect(&[("version", "3"), ("path", "/srv/nfs/strict")]);
    if has_low_ports() {
        let fs = result.unwrap();
        assert_eq!(fs.list(&fs.home()).unwrap(), []);
    } else {
        let refusal = result.err().unwrap();
        assert_eq!(refusal.kind, ErrorKind::PermissionDenied, "{refusal}");
        assert!(refusal.message.contains("insecure"), "{refusal}");
    }
}

#[test]
#[ignore = "needs servers"]
fn unusual_names_survive() {
    in_folder("names", |fs, folder| {
        // Bytes that are no UTF-8, as old systems wrote them.
        let name = names::decode(b"\xa4\xa4\xa4\xe5.txt");
        let file = folder.child(&name);
        write(fs, &file, WriteMode::CreateNew, b"x").unwrap();
        assert_eq!(fs.list(folder).unwrap()[0].name, name);
        let new = folder.child(&format!("{name}.old"));
        fs.rename(&file, &new, false).unwrap();
        fs.remove_file(&new).unwrap();
        // A name of which only the case changes.
        let (small, capital) = (folder.child("a"), folder.child("A"));
        write(fs, &small, WriteMode::CreateNew, b"small").unwrap();
        fs.rename(&small, &capital, false).unwrap();
        write(fs, &small, WriteMode::CreateNew, b"").unwrap();
        let refusal = fs.rename(&small, &capital, false);
        assert_eq!(kind(refusal), ErrorKind::AlreadyExists);
        fs.remove_file(&small).unwrap();
        fs.remove_file(&capital).unwrap();
    });
}
