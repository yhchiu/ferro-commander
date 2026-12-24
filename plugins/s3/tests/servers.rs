//! Uses the plugin like the program does, against real servers. Run with
//! `scripts/integration-tests.sh`.

use ferro_plugin::{ConnectRequest, Nobody, host::LoadedPlugin};
use ferro_vfs::*;
use std::{
    io::{Read, Write},
    sync::Arc,
};

/// Names in the answers of this one are encoded in another way, for example.
const GARAGE: &str = "http://127.0.0.1:3900";
const GARAGE_USER: &str = "GK000000000000000000000001";
const VERSITY: &str = "http://127.0.0.1:7070";
const VERSITY_ENCRYPTED: &str = "https://127.0.0.1:7443";

fn plugin() -> Arc<LoadedPlugin> {
    use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
    let program = std::env::current_exe().unwrap();
    let library = format!("{DLL_PREFIX}ferro_plugin_s3{DLL_SUFFIX}");
    // SAFETY: the library was built from this repository.
    unsafe { LoadedPlugin::load(&program.parent().unwrap().join(library)) }.unwrap()
}

fn connect(address: &str, path: &str, values: &[(&str, &str)]) -> Result<Arc<dyn Vfs>> {
    let host = std::env::var("FERRO_TEST_SERVER").expect("run scripts/integration-tests.sh");
    let garage_secret = format!("{:064}", 1);
    let login = match address {
        GARAGE => [("user", GARAGE_USER), ("password", &*garage_secret)],
        _ => [("user", "tester"), ("password", "not-a-secret")],
    };
    let mut request = ConnectRequest::default();
    let address = address.replace("127.0.0.1", &host);
    request.values.insert("host".into(), address);
    request.values.insert("path".into(), path.into());
    for (key, value) in login.iter().chain(values) {
        request.values.insert(key.to_string(), value.to_string());
    }
    plugin().connect(&request, &Nobody)
}

fn fingerprint() -> String {
    let refusal = connect(VERSITY_ENCRYPTED, "files", &[]).err().unwrap();
    assert_eq!(refusal.kind, ErrorKind::UntrustedCertificate, "{refusal}");
    refusal.detail.unwrap()
}

fn open(address: &str, path: &str) -> Arc<dyn Vfs> {
    if address.starts_with("https") {
        let trusted = fingerprint();
        return connect(address, path, &[("trusted_certificate", &trusted)]).unwrap();
    }
    connect(address, path, &[]).unwrap()
}

/// Runs a test in a new folder, which has to be empty again in the end.
fn in_folder(address: &str, name: &str, test: impl Fn(&dyn Vfs, &VPath)) {
    let fs = open(address, "files");
    let folder = VPath::new(&format!("/{name}-{}", address.rsplit(':').next().unwrap()));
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

fn names(fs: &dyn Vfs, path: &VPath) -> Vec<String> {
    let mut names: Vec<_> = fs.list(path).unwrap().into_iter().map(|e| e.name).collect();
    names.sort();
    names
}

fn data(len: usize) -> Vec<u8> {
    (0..len).map(|index| (index / 7 % 251) as u8).collect()
}

#[test]
#[ignore = "needs servers"]
fn garage_keeps_the_promises() {
    in_folder(GARAGE, "promises", conformance::check);
}

#[test]
#[ignore = "needs servers"]
fn versity_keeps_the_promises() {
    in_folder(VERSITY, "promises", conformance::check);
}

#[test]
#[ignore = "needs servers"]
fn encryption_and_the_promises() {
    in_folder(VERSITY_ENCRYPTED, "promises", conformance::check);
}

#[test]
#[ignore = "needs servers"]
fn addresses_lead_to_buckets_and_folders() {
    let garage = open(GARAGE, "files");
    assert_eq!(garage.label(), "s3+http://127.0.0.1:3900/files");
    let folder = VPath::new("/deep/inner");
    garage.create_dir(&folder.parent().unwrap()).unwrap();
    garage.create_dir(&folder).unwrap();
    write(&*garage, &folder.child("a.txt"), WriteMode::CreateNew, b"a").unwrap();

    let inner = open(GARAGE, "/files/deep/inner/");
    assert_eq!(inner.label(), "s3+http://127.0.0.1:3900/files/deep/inner");
    assert_eq!(names(&*inner, &VPath::root()), ["a.txt"]);
    assert_eq!(read(&*inner, &VPath::new("/a.txt"), 0), b"a");
    assert_eq!(
        kind(connect(GARAGE, "files/deep/nothing", &[])),
        ErrorKind::NotFound
    );
    assert_eq!(
        kind(connect(GARAGE, "files/deep/inner/a.txt", &[])),
        ErrorKind::NotADirectory
    );
    assert_eq!(kind(connect(GARAGE, "no-bucket", &[])), ErrorKind::NotFound);

    // The region is found out, and can be given.
    let regions = [("region", "garage")];
    assert!(connect(GARAGE, "files", &regions).is_ok());
    assert!(connect(GARAGE, "files", &[("region", "wrong")]).is_ok());

    garage.remove_file(&folder.child("a.txt")).unwrap();
    garage.remove_dir(&folder).unwrap();
    garage.remove_dir(&folder.parent().unwrap()).unwrap();
}

#[test]
#[ignore = "needs servers"]
fn buckets_look_like_folders() {
    for address in [GARAGE, VERSITY] {
        let server = open(address, "");
        let bucket = VPath::new("/ferro-test-bucket");
        assert!(names(&*server, &VPath::root()).contains(&"files".into()));
        // Garage does not let everybody do this.
        match server.create_dir(&bucket) {
            Ok(()) => {
                assert_eq!(kind(server.create_dir(&bucket)), ErrorKind::AlreadyExists);
                let file = bucket.child("a.txt");
                write(&*server, &file, WriteMode::CreateNew, b"a").unwrap();
                assert_eq!(read(&*server, &file, 0), b"a");
                assert_eq!(kind(server.remove_dir(&bucket)), ErrorKind::NotEmpty);
                server.remove_file(&file).unwrap();
                server.remove_dir(&bucket).unwrap();
                assert_eq!(kind(server.stat(&bucket)), ErrorKind::NotFound);
            }
            Err(error) => assert_eq!((address, error.kind), (GARAGE, ErrorKind::PermissionDenied)),
        }
        let stray = write(&*server, &VPath::new("/a.txt"), WriteMode::CreateNew, b"a");
        assert_eq!(kind(stray), ErrorKind::Unsupported);
        let renamed = server.rename(&VPath::new("/files"), &VPath::new("/other"), false);
        assert_eq!(kind(renamed), ErrorKind::Unsupported);
        assert_eq!(server.stat(&VPath::new("/files")).unwrap().kind, Kind::Dir);
        assert_eq!(
            kind(server.stat(&VPath::new("/nothing"))),
            ErrorKind::NotFound
        );
    }
}

#[test]
#[ignore = "needs servers"]
fn wrong_logins_are_noticed() {
    for address in [GARAGE, VERSITY] {
        for wrong in [("password", "wrong"), ("user", "nobody")] {
            let refusal = kind(connect(address, "files", &[wrong]));
            assert_eq!(refusal, ErrorKind::AuthFailed, "{address} {wrong:?}");
        }
        // Without a login there is only what everybody may see.
        let refusal = kind(connect(address, "files", &[("user", "")]));
        assert_eq!(refusal, ErrorKind::PermissionDenied, "{address}");
    }
    let ftp = connect("http://127.0.0.1:2121", "files", &[]);
    assert_eq!(kind(ftp), ErrorKind::ConnectionFailed);
    let web = connect("http://127.0.0.1:8480", "files", &[]);
    assert!(web.is_err());
}

#[test]
#[ignore = "needs servers"]
fn folders_stay_when_their_last_file_goes() {
    for address in [GARAGE, VERSITY] {
        in_folder(address, "last", |fs, folder| {
            // There is no marker for this one.
            let file = folder.child("implied").child("deep").child("a.txt");
            write(fs, &file, WriteMode::CreateNew, b"a").unwrap();
            assert_eq!(names(fs, folder), ["implied"]);
            let deep = file.parent().unwrap();
            fs.remove_file(&file).unwrap();
            assert_eq!(names(fs, &deep), [""; 0]);
            assert_eq!(names(fs, folder), ["implied"]);
            assert_eq!(fs.stat(&deep).unwrap().kind, Kind::Dir);
            let implied = deep.parent().unwrap();
            assert_eq!(kind(fs.remove_dir(&implied)), ErrorKind::NotEmpty);
            fs.remove_dir(&deep).unwrap();
            assert_eq!(kind(fs.list(&deep)), ErrorKind::NotFound);
            fs.remove_dir(&implied).unwrap();
            assert_eq!(names(fs, folder), [""; 0]);
        });
    }
}

#[test]
#[ignore = "needs servers"]
fn special_names_are_right() {
    for address in [GARAGE, VERSITY] {
        in_folder(address, "names", |fs, folder| {
            let special = [
                " a ",
                "%20",
                "+",
                "?a=b&c",
                "#x",
                "a:b",
                "é",
                "中文 (1).txt",
                "&amp;",
                "'\"",
                "<b>",
                "~",
                "[1]",
                "*",
                "\\",
            ];
            for name in special {
                let path = folder.child(name);
                let written = write(fs, &path, WriteMode::CreateNew, name.as_bytes());
                written.unwrap_or_else(|error| panic!("{address} {name:?}: {error:?}"));
            }
            let mut expected = special.map(str::to_owned);
            expected.sort();
            assert_eq!(names(fs, folder), expected, "{address}");
            for name in special {
                let (path, copy) = (folder.child(name), folder.child("copy"));
                assert_eq!(read(fs, &path, 0), name.as_bytes(), "{address} {name}");
                fs.rename(&path, &copy, false).unwrap();
                fs.rename(&copy, &path, false).unwrap();
                fs.remove_file(&path).unwrap();
            }
        });
    }
}

#[test]
#[ignore = "needs servers"]
fn many_files_are_all_there() {
    in_folder(VERSITY, "many", |fs, folder| {
        std::thread::scope(|scope| {
            for part in 0..8 {
                scope.spawn(move || {
                    for index in 0..150 {
                        let path = folder.child(&format!("{part}-{index}"));
                        write(fs, &path, WriteMode::Overwrite, b"").unwrap();
                    }
                });
            }
        });
        // An answer has no more than a thousand.
        assert_eq!(names(fs, folder).len(), 1200);
        let renamed = folder.child("renamed");
        let inner = folder.child("inner");
        fs.create_dir(&inner).unwrap();
        for index in 0..150 {
            let name = format!("0-{index}");
            fs.rename(&folder.child(&name), &inner.child(&name), false)
                .unwrap();
        }
        let deep = |folder: &VPath| folder.child("deep").child("deeper").child("a.txt");
        write(fs, &deep(&inner), WriteMode::CreateNew, b"a").unwrap();
        fs.rename(&inner, &renamed, false).unwrap();
        assert_eq!(names(fs, &renamed).len(), 151);
        assert_eq!(read(fs, &deep(&renamed), 0), b"a");
        assert_eq!(kind(fs.stat(&inner)), ErrorKind::NotFound);
        fs.remove_file(&deep(&renamed)).unwrap();
        // It moves along, though nothing is left on the server that shows it.
        fs.rename(&renamed, &inner, false).unwrap();
        assert_eq!(names(fs, &inner.child("deep")), ["deeper"]);
        fs.rename(&inner, &renamed, false).unwrap();
        fs.remove_dir(&deep(&renamed).parent().unwrap()).unwrap();
        fs.remove_dir(&renamed.child("deep")).unwrap();
        std::thread::scope(|scope| {
            for part in 0..8 {
                scope.spawn(move || {
                    let folder = match part {
                        0 => &folder.child("renamed"),
                        _ => folder,
                    };
                    for index in 0..150 {
                        fs.remove_file(&folder.child(&format!("{part}-{index}")))
                            .unwrap();
                    }
                });
            }
        });
        fs.remove_dir(&renamed).unwrap();
    });
}

#[test]
#[ignore = "needs servers"]
fn large_files_are_sent_in_parts() {
    for address in [GARAGE, VERSITY_ENCRYPTED] {
        in_folder(address, "large", |fs, folder| {
            let (path, data) = (folder.child("large.bin"), data(50 << 20));
            write(fs, &path, WriteMode::CreateNew, &data).unwrap();
            assert_eq!(fs.stat(&path).unwrap().size, data.len() as u64);
            assert!(read(fs, &path, 0) == data);
            let offset = data.len() - 1000;
            assert!(read(fs, &path, offset as u64) == data[offset..]);
            assert_eq!(read(fs, &path, data.len() as u64), b"");
            assert_eq!(read(fs, &path, data.len() as u64 + 5), b"");

            // Nobody sees a file that was not finished.
            let mut stream = fs
                .open_write(&path, &WriteOptions::new(WriteMode::Overwrite))
                .unwrap();
            stream.write_all(&data[..40 << 20]).unwrap();
            drop(stream);
            assert!(read(fs, &path, 0) == data);
            // The size is not always known, or right.
            let mut stream = fs
                .open_write(&path, &WriteOptions::new(WriteMode::Overwrite))
                .unwrap();
            stream.write_all(&data[..33 << 20]).unwrap();
            stream.finish().unwrap();
            assert!(read(fs, &path, 0) == data[..33 << 20]);
            fs.remove_file(&path).unwrap();
        });
    }
}

#[test]
#[ignore = "needs servers"]
fn a_full_server_says_so() {
    let small = open(VERSITY, "small");
    let file = VPath::new("/large.bin");
    let failed = write(&*small, &file, WriteMode::Overwrite, &data(6 << 20));
    assert!(failed.is_err());
    assert_eq!(kind(small.stat(&file)), ErrorKind::NotFound);
}

/// These servers do not lead anywhere but to the other container.
#[test]
#[ignore = "needs servers"]
fn proxy_servers_lead_to_hidden_servers() {
    let host = std::env::var("FERRO_TEST_SERVER").unwrap();
    for proxy in [
        format!("socks5h://tester:proxy-secret@{host}:1080"),
        format!("http://tester:proxy-secret@{host}:3128"),
    ] {
        let secret = format!("{:064}", 1);
        // The bucket is in front of the name here.
        let values = [
            ("proxy", &*proxy),
            ("user", GARAGE_USER),
            ("password", &secret),
            ("style", "host"),
        ];
        let fs = connect("http://hidden.example:3900", "files", &values).unwrap();
        let file = VPath::new("/through a proxy");
        write(&*fs, &file, WriteMode::Overwrite, b"x").unwrap();
        assert_eq!(read(&*fs, &file, 0), b"x");
        fs.remove_file(&file).unwrap();
    }
}
