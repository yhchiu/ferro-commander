//! Uses the plugin like the program does, against a real server. Run with
//! `scripts/integration-tests.sh`.

use ferro_plugin::{Answer, ConnectRequest, Nobody, Question, User, host::LoadedPlugin};
use ferro_vfs::*;
use std::{
    io::{Read, Write},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// Passwords as they are, without encryption.
const BASIC: &str = "http://127.0.0.1:8480/dav";
const DIGEST: &str = "https://127.0.0.1:8443/dav";

fn plugin() -> Arc<LoadedPlugin> {
    use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
    let program = std::env::current_exe().unwrap();
    let library = format!("{DLL_PREFIX}ferro_plugin_webdav{DLL_SUFFIX}");
    // SAFETY: the library was built from this repository.
    unsafe { LoadedPlugin::load(&program.parent().unwrap().join(library)) }.unwrap()
}

fn connect(address: &str, values: &[(&str, &str)], user: &dyn User) -> Result<Arc<dyn Vfs>> {
    let host = std::env::var("FERRO_TEST_SERVER").expect("run scripts/integration-tests.sh");
    let mut request = ConnectRequest::default();
    let address = address.replace("127.0.0.1", &host);
    request.values.insert("host".into(), address);
    for (key, value) in values {
        request.values.insert(key.to_string(), value.to_string());
    }
    plugin().connect(&request, user)
}

const LOGIN: [(&str, &str); 2] = [("user", "tester"), ("password", "not-a-secret")];

fn fingerprint() -> String {
    let refusal = connect(DIGEST, &LOGIN, &Nobody).err().unwrap();
    assert_eq!(refusal.kind, ErrorKind::UntrustedCertificate, "{refusal}");
    refusal.detail.unwrap()
}

/// Connects without any questions.
fn open(address: &str) -> Arc<dyn Vfs> {
    let mut values = LOGIN.to_vec();
    let trusted;
    if address.starts_with("https") {
        trusted = fingerprint();
        values.push(("trusted_certificate", &trusted));
    }
    connect(address, &values, &Nobody).unwrap()
}

/// Runs a test in a new folder, which has to be empty again in the end.
fn in_folder(address: &str, name: &str, test: impl Fn(&dyn Vfs, &VPath)) {
    let fs = open(address);
    let scheme = address.split_once("://").unwrap().0;
    let folder = VPath::new(&format!("/{name}-{scheme}"));
    fs.create_dir(&folder).unwrap();
    test(&*fs, &folder);
    fs.remove_dir(&folder).unwrap();
}

fn write(fs: &dyn Vfs, path: &VPath, mode: WriteMode, data: &[u8]) -> Result<()> {
    let options = WriteOptions {
        size: Some(data.len() as u64),
        ..WriteOptions::new(mode)
    };
    let mut stream = fs.open_write(path, &options)?;
    stream.write_all(data)?;
    stream.finish()
}

fn read(fs: &dyn Vfs, path: &VPath, offset: u64) -> Vec<u8> {
    let mut data = Vec::new();
    let mut stream = fs.open_read(path, offset).unwrap();
    stream.read_to_end(&mut data).unwrap();
    data
}

fn kind<T>(result: Result<T>) -> ErrorKind {
    result.err().expect("it should have failed").kind
}

#[test]
#[ignore = "needs servers"]
fn the_time_of_creation_comes_with_a_list() {
    in_folder(BASIC, "details", |fs, folder| {
        let file = folder.child("a");
        write(fs, &file, WriteMode::CreateNew, b"x").unwrap();
        let entry = fs.list(folder).unwrap().remove(0);
        println!("{entry:?}");
        assert!(entry.created.unwrap().abs_diff(entry.modified.unwrap()) < 60_000);
        assert_eq!((entry.owner, entry.accessed), (None, None));
        fs.remove_file(&file).unwrap();
    });
}

#[test]
#[ignore = "needs servers"]
fn plain_passwords_and_the_promises() {
    in_folder(BASIC, "promises", conformance::check);
}

#[test]
#[ignore = "needs servers"]
fn encryption_and_the_promises() {
    in_folder(DIGEST, "promises", conformance::check);
}

/// Answers questions one after the other.
struct Typing(Mutex<Vec<&'static str>>);

impl User for Typing {
    fn ask(&self, question: &Question) -> Result<Answer> {
        assert_eq!(question.title.get("en"), "Log in to 127.0.0.1");
        let mut answers = self.0.lock().unwrap();
        if answers.is_empty() {
            return Err(ErrorKind::Cancelled.into());
        }
        let values = [("user", "tester"), ("password", answers.remove(0))];
        let values = values.map(|(key, value)| (key.to_owned(), value.to_owned()));
        Ok(Answer {
            values: values.into(),
        })
    }
}

#[test]
#[ignore = "needs servers"]
fn passwords_are_asked_for_until_they_are_right() {
    for address in [BASIC, DIGEST] {
        let trusted = if address == DIGEST {
            fingerprint()
        } else {
            String::new()
        };
        let trust = ("trusted_certificate", &*trusted);
        let user = Typing(Mutex::new(vec!["wrong", "not-a-secret", "never needed"]));
        let fs = connect(address, &[trust], &user).unwrap();
        assert_eq!(user.0.lock().unwrap().len(), 1);
        assert!(fs.label().contains("tester@127.0.0.1"), "{}", fs.label());
        let user = Typing(Mutex::new(vec!["wrong"; 9]));
        let wrong = [trust, ("user", "tester"), ("password", "typed wrong")];
        assert_eq!(kind(connect(address, &wrong, &user)), ErrorKind::AuthFailed);
        assert_eq!(user.0.lock().unwrap().len(), 6, "not forever");
        let user = Typing(Mutex::default());
        assert_eq!(
            kind(connect(address, &[trust], &user)),
            ErrorKind::Cancelled
        );
    }
}

#[test]
#[ignore = "needs servers"]
fn addresses_lead_to_folders() {
    let fs = open("http://127.0.0.1:8480/moved/");
    assert_eq!(fs.label(), "http://tester@127.0.0.1:8480/dav");
    assert!(!fs.caps().has(Caps::SET_MODIFIED), "WebDAV has no way");
    let file = VPath::new("/address");
    write(&*fs, &file, WriteMode::CreateNew, b"x").unwrap();
    let refused = |address| kind(connect(address, &LOGIN, &Nobody));
    assert_eq!(
        refused("http://127.0.0.1:8480/dav/address"),
        ErrorKind::NotADirectory
    );
    fs.remove_file(&file).unwrap();
    assert_eq!(refused("http://127.0.0.1:8480/dav/x"), ErrorKind::NotFound);
    assert_eq!(refused("http://127.0.0.1:8480/"), ErrorKind::Unsupported);
    // The password must not go to strangers.
    assert_eq!(refused("http://127.0.0.1:8480/elsewhere"), ErrorKind::Other);
    assert_eq!(refused("http://127.0.0.1:1/"), ErrorKind::ConnectionFailed);
    let values = [("port", "8480"), ("path", "/dav"), LOGIN[0], LOGIN[1]];
    let fs = connect("dav://127.0.0.1", &values, &Nobody).unwrap();
    assert_eq!(fs.label(), "http://tester@127.0.0.1:8480/dav");
}

#[test]
#[ignore = "needs servers"]
fn refusals_have_a_reason() {
    in_folder(BASIC, "refusals", |fs, folder| {
        let (dir, file) = (folder.child("dir"), folder.child("file"));
        fs.create_dir(&dir).unwrap();
        write(fs, &file, WriteMode::CreateNew, b"old").unwrap();
        assert_eq!(kind(fs.remove_file(&dir)), ErrorKind::IsADirectory);
        assert_eq!(kind(fs.remove_dir(&file)), ErrorKind::NotADirectory);
        assert_eq!(kind(fs.list(&file)), ErrorKind::NotADirectory);
        assert_eq!(kind(fs.create_dir(&file)), ErrorKind::AlreadyExists);
        let overwritten = write(fs, &dir, WriteMode::Overwrite, b"");
        assert_eq!(kind(overwritten), ErrorKind::IsADirectory);
        let nowhere = write(fs, &dir.child("a").child("b"), WriteMode::CreateNew, b"");
        assert_eq!(kind(nowhere), ErrorKind::NotFound);
        // Folders move with everything, but never over others.
        write(fs, &dir.child("inside"), WriteMode::CreateNew, b"x").unwrap();
        let other = folder.child("other");
        fs.create_dir(&other).unwrap();
        assert_eq!(
            kind(fs.rename(&dir, &other, false)),
            ErrorKind::AlreadyExists
        );
        fs.remove_dir(&other).unwrap();
        fs.rename(&dir, &other, false).unwrap();
        fs.remove_file(&other.child("inside")).unwrap();
        fs.remove_dir(&other).unwrap();
        fs.remove_file(&file).unwrap();
    });
}

#[test]
#[ignore = "needs servers"]
fn unfinished_files_do_not_stay() {
    in_folder(DIGEST, "unfinished", |fs, folder| {
        let old = folder.child("old");
        write(fs, &old, WriteMode::CreateNew, b"old").unwrap();
        for (path, size) in [(&old, None), (&folder.child("new"), Some(3 << 20))] {
            let options = WriteOptions {
                size,
                ..WriteOptions::new(WriteMode::Overwrite)
            };
            let mut stream = fs.open_write(path, &options).unwrap();
            stream.write_all(&vec![1; 2 << 20]).unwrap();
            drop(stream);
        }
        // The server needs a moment to notice.
        let start = Instant::now();
        while fs.list(folder).unwrap().len() > 1 {
            assert!(start.elapsed() < Duration::from_secs(5), "half a file");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(read(fs, &old, 0), b"old");
        fs.remove_file(&old).unwrap();
    });
}

#[test]
#[ignore = "needs servers"]
fn a_full_disk_is_noticed() {
    let fs = open("http://127.0.0.1:8480/small");
    let file = VPath::new("/file");
    let result = write(&*fs, &file, WriteMode::CreateNew, &vec![1; 6 << 20]);
    assert_eq!(kind(result), ErrorKind::NoSpace);
    assert_eq!(fs.list(&VPath::root()).unwrap(), []);
}

#[test]
#[ignore = "needs servers"]
fn files_can_be_too_large_for_a_server() {
    let fs = open("http://127.0.0.1:8480/limited");
    let file = VPath::new("/large");
    let error = write(&*fs, &file, WriteMode::CreateNew, &vec![1; 3 << 20]).unwrap_err();
    // The disk is not full.
    assert_eq!(error.kind, ErrorKind::Other, "{error:?}");
    assert_eq!(error.detail.as_deref(), Some(VfsError::TOO_LARGE));
    write(&*fs, &file, WriteMode::CreateNew, &[1; 1000]).unwrap();
    fs.remove_file(&file).unwrap();
}

#[test]
#[ignore = "needs servers"]
fn reading_can_start_anywhere() {
    let data: Vec<u8> = (0..1_000_000_u32).map(|i| (i % 251) as u8).collect();
    let file = VPath::new("/anywhere");
    write(&*open(BASIC), &file, WriteMode::Overwrite, &data).unwrap();
    for address in [BASIC, "http://127.0.0.1:8480/simple"] {
        let fs = open(address);
        for start in [0, 1, 999_999, 1_000_000, 2_000_000] {
            let expected = data.get(start..).unwrap_or_default();
            assert!(read(&*fs, &file, start as u64) == expected, "{start}");
        }
    }
    open(BASIC).remove_file(&file).unwrap();
}

/// `scripts/test-servers/hidden.sh` starts them.
#[test]
#[ignore = "needs servers"]
fn through_proxy_servers() {
    // Not even its name is known outside.
    let hidden = [BASIC, DIGEST].map(|address| address.replace("127.0.0.1", "hidden.example"));
    let host = std::env::var("FERRO_TEST_SERVER").unwrap();
    let open = |address: &str, proxy: &str, trusted: &str| {
        let more = [("proxy", proxy), ("trusted_certificate", trusted)];
        connect(address, &[&LOGIN[..], &more].concat(), &Nobody)
    };
    let refused = |address: &str, proxy: &str| open(address, proxy, "").err().unwrap();
    for address in &hidden {
        let refusal = refused(address, "");
        assert_eq!(refusal.kind, ErrorKind::ConnectionFailed, "{refusal}");
        for (scheme, port) in [("http", 3128), ("socks5h", 1080)] {
            let proxy = |password: &str| format!("{scheme}://tester:{password}@{host}:{port}");
            let refusal = refused(address, &proxy("wrong"));
            assert_eq!(refusal.kind, ErrorKind::ConnectionFailed, "{refusal}");
            println!("{address} {scheme}: {refusal}");

            let proxy = proxy("proxy-secret");
            let trusted = if address.starts_with("https") {
                let refusal = refused(address, &proxy);
                assert_eq!(refusal.kind, ErrorKind::UntrustedCertificate, "{refusal}");
                refusal.detail.unwrap()
            } else {
                String::new()
            };
            let fs = open(address, &proxy, &trusted).unwrap();
            let folder = VPath::new("/proxy");
            fs.create_dir(&folder).unwrap();
            conformance::check(&*fs, &folder);
            fs.remove_dir(&folder).unwrap();
        }
    }
}
