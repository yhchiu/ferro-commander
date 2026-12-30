//! Uses the plugin like the program does, against real OpenSSH servers. Run with
//! `scripts/integration-tests.sh`.

use ferro_plugin::{Answer, ConnectRequest, Question, User, host::LoadedPlugin};
use ferro_vfs::*;
use std::{
    io::{Read, Write},
    sync::Arc,
};

/// Can do everything.
const USUAL: u16 = 2242;
/// Has none of the additions of OpenSSH.
const PLAIN: u16 = 2247;

/// Trusts every server.
struct Trusting;

impl User for Trusting {
    fn ask(&self, question: &Question) -> Result<Answer> {
        assert!(question.fields.is_empty(), "everything else is known");
        Ok(Answer::default())
    }
}

fn connect(port: u16, start: &str) -> Result<Arc<dyn Vfs>> {
    let host = std::env::var("FERRO_TEST_SERVER").expect("run scripts/integration-tests.sh");
    connect_to(&host, port, start, "")
}

fn connect_to(host: &str, port: u16, start: &str, proxy: &str) -> Result<Arc<dyn Vfs>> {
    use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
    let program = std::env::current_exe().unwrap();
    let library = format!("{DLL_PREFIX}ferro_plugin_sftp{DLL_SUFFIX}");
    // SAFETY: the library was built from this repository.
    let plugin = unsafe { LoadedPlugin::load(&program.parent().unwrap().join(library)) }.unwrap();
    let mut request = ConnectRequest::default();
    for (key, value) in [
        ("host", host),
        ("port", &port.to_string()),
        ("user", "tester"),
        ("password", "not-a-secret"),
        ("path", start),
        ("proxy", proxy),
    ] {
        request.values.insert(key.into(), value.into());
    }
    plugin.connect(&request, &Trusting)
}

/// Runs a test in a new folder, which has to be empty again in the end.
fn in_folder(port: u16, parent: &str, name: &str, test: impl FnOnce(&dyn Vfs, &VPath)) {
    let fs = connect(port, parent).unwrap();
    let folder = fs.home().child(&format!("{name}-{port}"));
    fs.create_dir(&folder).unwrap();
    test(&*fs, &folder);
    fs.remove_dir(&folder).unwrap();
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

#[test]
#[ignore = "needs servers"]
fn openssh_keeps_the_promises() {
    in_folder(USUAL, "", "promises", |fs, folder| {
        assert!(fs.caps().has(Caps::SPACE));
        conformance::check(fs, folder);
    });
}

#[test]
#[ignore = "needs servers"]
fn owners_and_the_last_access_come_with_a_list() {
    in_folder(PLAIN, "", "details", |fs, folder| {
        let file = folder.child("a");
        write(fs, &file, WriteMode::CreateNew, b"x").unwrap();
        let entry = fs.list(folder).unwrap().remove(0);
        println!("{entry:?}");
        let owners = [&entry.owner, &entry.group].map(|id| id.as_ref().unwrap().parse::<u32>());
        assert!(owners.iter().all(Result::is_ok), "{entry:?}");
        assert!(entry.accessed.unwrap().abs_diff(entry.modified.unwrap()) < 60_000);
        fs.remove_file(&file).unwrap();
    });
}

#[test]
#[ignore = "needs servers"]
fn other_servers_keep_the_promises() {
    in_folder(PLAIN, "", "promises", |fs, folder| {
        assert!(!fs.caps().has(Caps::SPACE));
        conformance::check(fs, folder);
    });
}

#[test]
#[ignore = "needs servers"]
fn links_are_made_and_followed() {
    in_folder(USUAL, "", "links", |fs, folder| {
        let (dir, file) = (folder.child("dir"), folder.child("dir").child("file"));
        fs.create_dir(&dir).unwrap();
        write(fs, &file, WriteMode::CreateNew, b"12345").unwrap();
        let links = [
            ("to-dir", "dir", Kind::LinkToDir),
            ("to-file", "dir/file", Kind::LinkToFile),
            ("to-nothing", "沒有", Kind::LinkToFile),
        ];
        for (name, target, _) in links {
            fs.create_symlink(&folder.child(name), target).unwrap();
        }
        let again = fs.create_symlink(&folder.child("to-dir"), "x");
        assert_eq!(kind(again), ErrorKind::AlreadyExists);
        let listed = fs.list(folder).unwrap();
        for (name, target, kind) in links {
            let entry = listed.iter().find(|entry| entry.name == name).unwrap();
            assert_eq!(
                (entry.kind, entry.link_target.as_deref()),
                (kind, Some(target))
            );
            conformance::check_same(entry, fs.stat(&folder.child(name)).unwrap());
        }
        assert_eq!(fs.stat(&folder.child("to-file")).unwrap().size, 5);
        assert_eq!(fs.list(&folder.child("to-dir")).unwrap().len(), 1);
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
fn permissions_can_be_changed() {
    in_folder(USUAL, "", "permissions", |fs, folder| {
        let file = folder.child("file");
        write(fs, &file, WriteMode::CreateNew, b"old").unwrap();
        let set = |mode, modified| {
            let change = MetaChange {
                mode,
                modified,
                ..MetaChange::default()
            };
            fs.set_meta(&file, &change)
        };
        set(Some(0o400), Some(86_400_000)).unwrap();
        let entry = fs.stat(&file).unwrap();
        assert_eq!(
            (entry.mode, entry.modified),
            (Some(0o400), Some(86_400_000))
        );
        assert!(entry.readonly);
        let refusal = write(fs, &file, WriteMode::Overwrite, b"new");
        assert_eq!(kind(refusal), ErrorKind::PermissionDenied);
        assert_eq!(read(fs, &file), b"old");
        // The protocol has no room for these.
        assert_eq!(kind(set(None, Some(-1000))), ErrorKind::Unsupported);
        assert_eq!(kind(set(None, Some(1 << 50))), ErrorKind::Unsupported);
        fs.remove_file(&file).unwrap();
        let forbidden = write(fs, &VPath::new("/etc/new"), WriteMode::CreateNew, b"");
        assert_eq!(kind(forbidden), ErrorKind::PermissionDenied);
    });
}

/// Servers answer most of these with the same number.
#[test]
#[ignore = "needs servers"]
fn refusals_have_a_reason() {
    for port in [USUAL, PLAIN] {
        in_folder(port, "", "refusals", |fs, folder| {
            let (dir, file) = (folder.child("dir"), folder.child("file"));
            fs.create_dir(&dir).unwrap();
            write(fs, &file, WriteMode::CreateNew, b"").unwrap();
            assert_eq!(kind(fs.remove_file(&dir)), ErrorKind::IsADirectory);
            assert_eq!(kind(fs.remove_dir(&file)), ErrorKind::NotADirectory);
            let overwritten = write(fs, &dir, WriteMode::Overwrite, b"");
            assert_eq!(kind(overwritten), ErrorKind::IsADirectory);
            assert_eq!(kind(fs.create_dir(&file)), ErrorKind::AlreadyExists);
            assert_eq!(kind(fs.list(&file)), ErrorKind::NotADirectory);
            let missing = write(fs, &folder.child("x"), WriteMode::Append, b"");
            assert_eq!(kind(missing), ErrorKind::NotFound);
            fs.remove_file(&file).unwrap();
            fs.remove_dir(&dir).unwrap();
        });
    }
}

#[test]
#[ignore = "needs servers"]
fn a_full_disk_and_another_disk_are_noticed() {
    in_folder(USUAL, "/srv/small", "full", |fs, folder| {
        let space = fs.space(folder).unwrap();
        assert_eq!(space.total, 4 << 20);
        let file = folder.child("file");
        let result = write(fs, &file, WriteMode::CreateNew, &vec![1; 6 << 20]);
        assert_eq!(kind(result), ErrorKind::NoSpace);
        let elsewhere = VPath::new("/srv/files/from-small");
        for overwrite in [false, true] {
            let moved = fs.rename(&file, &elsewhere, overwrite);
            assert_eq!(kind(moved), ErrorKind::CrossDevice);
        }
        fs.remove_file(&file).unwrap();
    });
}

#[test]
#[ignore = "needs servers"]
fn the_case_of_a_name_can_change() {
    for port in [USUAL, PLAIN] {
        in_folder(port, "", "case", |fs, folder| {
            let (small, capital) = (folder.child("a"), folder.child("A"));
            write(fs, &small, WriteMode::CreateNew, b"small").unwrap();
            fs.rename(&small, &capital, false).unwrap();
            write(fs, &small, WriteMode::CreateNew, b"").unwrap();
            let refusal = fs.rename(&small, &capital, false);
            assert_eq!(kind(refusal), ErrorKind::AlreadyExists);
            assert_eq!(read(fs, &capital), b"small");
            fs.remove_file(&small).unwrap();
            fs.remove_file(&capital).unwrap();
        });
    }
}

#[test]
#[ignore = "needs servers"]
fn unusual_names_survive() {
    in_folder(USUAL, "", "names", |fs, folder| {
        // Bytes that are no UTF-8, as old systems wrote them.
        let name = names::decode(b"\xa4\xa4\xa4\xe5.txt");
        let file = folder.child(&name);
        write(fs, &file, WriteMode::CreateNew, b"x").unwrap();
        assert_eq!(fs.list(folder).unwrap()[0].name, name);
        let new = folder.child(&format!("{name}.old"));
        fs.rename(&file, &new, false).unwrap();
        fs.remove_file(&new).unwrap();
    });
}

/// `scripts/test-servers/hidden.sh` starts them.
#[test]
#[ignore = "needs servers"]
fn through_proxy_servers() {
    // Not even its name is known outside.
    let hidden = "hidden.example";
    let refusal = connect_to(hidden, USUAL, "", "").err().unwrap();
    assert_eq!(refusal.kind, ErrorKind::ConnectionFailed, "{refusal}");

    let host = std::env::var("FERRO_TEST_SERVER").unwrap();
    for (scheme, port) in [("http", 3128), ("socks5h", 1080)] {
        let proxy = |password: &str| format!("{scheme}://tester:{password}@{host}:{port}");
        let refusal = connect_to(hidden, USUAL, "", &proxy("wrong")).err();
        let refusal = refusal.unwrap();
        assert_eq!(refusal.kind, ErrorKind::ConnectionFailed);
        let expected = "the user or the password is wrong";
        assert!(refusal.message.ends_with(expected), "{refusal}");

        let fs = connect_to(hidden, USUAL, "", &proxy("proxy-secret")).unwrap();
        let folder = fs.home().child("proxy-sftp");
        fs.create_dir(&folder).unwrap();
        conformance::check(&*fs, &folder);
        fs.remove_dir(&folder).unwrap();
    }
}
