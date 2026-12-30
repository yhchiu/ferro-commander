//! Uses the plugin like the program does, against a real Samba server. Run with
//! `scripts/integration-tests.sh`.

use ferro_plugin::{ConnectRequest, Nobody, host::LoadedPlugin};
use ferro_vfs::*;
use std::{
    io::{Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::{Arc, Mutex},
    time::Duration,
};

fn connect(values: &[(&str, &str)]) -> Result<Arc<dyn Vfs>> {
    use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
    let host = std::env::var("FERRO_TEST_SERVER").expect("run scripts/integration-tests.sh");
    let folder = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned();
    let library = folder.join(format!("{DLL_PREFIX}ferro_plugin_smb{DLL_SUFFIX}"));
    // SAFETY: the library was built from this repository.
    let plugin = unsafe { LoadedPlugin::load(&library) }.unwrap();
    let mut request = ConnectRequest::default();
    request.values.insert("host".into(), host);
    request.values.insert("port".into(), "4455".into());
    for (key, value) in values {
        request.values.insert(key.to_string(), value.to_string());
    }
    plugin.connect(&request, &Nobody)
}

const TESTER: [(&str, &str); 2] = [("user", "tester"), ("password", "not-a-secret")];

fn check_share(share: &str, folder: &str) {
    let fs = connect(&TESTER).unwrap();
    let folder = VPath::root().child(share).child(folder);
    fs.create_dir(&folder).unwrap();
    conformance::check(&*fs, &folder);
    fs.remove_dir(&folder).unwrap();
}

#[test]
#[ignore = "needs servers"]
fn ordinary_share() {
    check_share("files", "smb-ordinary");
}

#[test]
#[ignore = "needs servers"]
fn the_time_of_creation_and_attributes_come_with_a_list() {
    let fs = connect(&TESTER).unwrap();
    let folder = VPath::new("/files/smb-details");
    fs.create_dir(&folder).unwrap();
    let entries = fs.list(&VPath::new("/files")).unwrap();
    let entry = entries.iter().find(|entry| entry.name == "smb-details");
    let entry = entry.unwrap();
    println!("{entry:?}");
    assert!(entry.created.unwrap().abs_diff(entry.modified.unwrap()) < 60_000);
    // It is a folder for Windows as well.
    assert_eq!(entry.attributes.unwrap() & 0x10, 0x10);
    assert_eq!((entry.owner.clone(), entry.accessed), (None, None));
    fs.remove_dir(&folder).unwrap();
}

#[test]
#[ignore = "needs servers"]
fn encrypted_share() {
    check_share("encrypted", "smb-encrypted");
}

#[test]
#[ignore = "needs servers"]
fn shares_are_the_top_folders() {
    let fs = connect(&TESTER).unwrap();
    assert_eq!(fs.label(), "smb://tester@127.0.0.1:4455");
    assert!(fs.home().is_root());
    let mut shares: Vec<_> = fs
        .list(&VPath::root())
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    shares.sort();
    assert_eq!(shares, ["encrypted", "files", "public"]);
    let refusal = fs.create_dir(&VPath::new("/new-share")).unwrap_err();
    assert_ne!(refusal.kind, ErrorKind::ConnectionFailed, "{refusal}");
    let refusal = fs
        .rename(&VPath::new("/files/a"), &VPath::new("/encrypted/a"), false)
        .unwrap_err();
    assert_eq!(refusal.kind, ErrorKind::CrossDevice);
}

#[test]
#[ignore = "needs servers"]
fn guests_can_read_public_shares() {
    let fs = connect(&[("path", r"\public")]).unwrap();
    assert_eq!(fs.home().as_str(), "/public");
    let mut text = String::new();
    fs.open_read(&VPath::new("/public/readme.txt"), 0)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(text, "hello\n");
    let refusal = fs.create_dir(&VPath::new("/public/new")).unwrap_err();
    assert!(
        matches!(
            refusal.kind,
            ErrorKind::PermissionDenied | ErrorKind::ReadOnly
        ),
        "{refusal}"
    );
    let refusal = fs.list(&VPath::new("/files")).unwrap_err();
    assert_eq!(refusal.kind, ErrorKind::PermissionDenied, "{refusal}");
}

#[test]
#[ignore = "needs servers"]
fn refusals_have_a_reason() {
    let kind = |values: &[(&str, &str)]| connect(values).err().unwrap().kind;
    assert_eq!(
        kind(&[("user", "tester"), ("password", "wrong")]),
        ErrorKind::AuthFailed
    );
    assert_eq!(kind(&[("port", "1")]), ErrorKind::ConnectionFailed);
    assert_eq!(
        kind(&[TESTER[0], TESTER[1], ("path", "no-such-share")]),
        ErrorKind::NotFound
    );
}

#[test]
#[ignore = "needs servers"]
fn read_only_files_can_be_deleted() {
    let fs = connect(&TESTER).unwrap();
    let file = VPath::new("/files/smb-read-only");
    let options = WriteOptions::new(WriteMode::CreateNew);
    fs.open_write(&file, &options).unwrap().finish().unwrap();
    let change = MetaChange {
        readonly: Some(true),
        ..MetaChange::default()
    };
    fs.set_meta(&file, &change).unwrap();
    assert!(fs.stat(&file).unwrap().readonly);
    fs.remove_file(&file).unwrap();
    assert_eq!(fs.stat(&file).unwrap_err().kind, ErrorKind::NotFound);
}

/// Forwards connections to the server and cuts them all when told to.
struct Relay {
    port: u16,
    open: Arc<Mutex<Vec<TcpStream>>>,
}

impl Relay {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let open = Arc::new(Mutex::new(Vec::new()));
        let sockets = open.clone();
        std::thread::spawn(move || {
            for client in listener.incoming() {
                let client = client.unwrap();
                let server = TcpStream::connect("127.0.0.1:4455").unwrap();
                for (from, to) in [(&client, &server), (&server, &client)] {
                    let (mut from, mut to) = (from.try_clone().unwrap(), to.try_clone().unwrap());
                    std::thread::spawn(move || std::io::copy(&mut from, &mut to));
                }
                sockets.lock().unwrap().extend([client, server]);
            }
        });
        Self { port, open }
    }

    fn cut(&self) {
        for socket in self.open.lock().unwrap().drain(..) {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }
}

#[test]
#[ignore = "needs servers"]
fn a_broken_connection_is_replaced() {
    let relay = Relay::start();
    let port = relay.port.to_string();
    let fs = connect(&[TESTER[0], TESTER[1], ("port", &port)]).unwrap();
    let folder = VPath::new("/files");
    fs.list(&folder).unwrap();
    relay.cut();
    fs.list(&folder).unwrap();
    // Changing something works too once the loss was noticed.
    relay.cut();
    std::thread::sleep(Duration::from_millis(200));
    let created = folder.child("smb-after-loss");
    fs.create_dir(&created).unwrap();
    fs.remove_dir(&created).unwrap();
}

#[test]
#[ignore = "needs servers"]
fn files_that_are_in_use_for_a_moment_can_be_written() {
    let folder = VPath::new("/files");
    let file = folder.child("smb-in-use");
    let fs = connect(&TESTER).unwrap();
    let write = |mode| -> Result<()> {
        let mut stream = fs.open_write(&file, &WriteOptions::new(mode))?;
        stream.write_all(&[7; 2_000_000])?;
        stream.finish()
    };
    write(WriteMode::CreateNew).unwrap();

    let other = connect(&TESTER).unwrap();
    let begin = || {
        let mut stream = other.open_read(&file, 0).unwrap();
        stream.read_exact(&mut [0; 10]).unwrap();
        stream
    };
    let reading = begin();
    let refusal = write(WriteMode::Overwrite).unwrap_err();
    assert_eq!(refusal.kind, ErrorKind::InUse, "it takes too long");
    std::thread::scope(|scope| {
        scope.spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            drop(reading);
        });
        write(WriteMode::Overwrite).unwrap();
    });
    fs.remove_file(&file).unwrap();
}
