//! Uses the plugin like the program does, against real servers. Run with
//! `scripts/integration-tests.sh`.

use ferro_plugin::{ConnectRequest, Nobody, host::LoadedPlugin};
use ferro_vfs::*;
use std::{
    io::{Read, Write},
    sync::Arc,
};

const VSFTPD: &str = "2121";
const VSFTPD_IMPLICIT: &str = "2990";
const MLSD: &str = "2122";
const BIG5: &str = "2123";
const TLS13: &str = "2124";
const STRICT: &str = "2125";

fn try_connect(port: &str, extra: &[(&str, &str)]) -> Result<Arc<dyn Vfs>> {
    use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
    let host = std::env::var("FERRO_TEST_SERVER").expect("run scripts/integration-tests.sh");
    let folder = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned();
    let library = folder.join(format!("{DLL_PREFIX}ferro_plugin_ftp{DLL_SUFFIX}"));
    // SAFETY: the library was built from this repository.
    let plugin = unsafe { LoadedPlugin::load(&library) }.unwrap();
    let mut request = ConnectRequest::default();
    let basic = [
        ("port", port),
        ("user", "tester"),
        ("password", "not-a-secret"),
    ];
    for (key, value) in basic.iter().chain(extra) {
        request.values.insert(key.to_string(), value.to_string());
    }
    request.values.entry("host".into()).or_insert(host);
    plugin.connect(&request, &Nobody)
}

/// Connects with TLS, confirming the certificate of the server like a user.
fn connect_tls(port: &str, security: &str) -> Arc<dyn Vfs> {
    let refusal = try_connect(port, &[("security", security)]).err().unwrap();
    assert_eq!(refusal.kind, ErrorKind::UntrustedCertificate, "{refusal}");
    let fingerprint = refusal.detail.unwrap();
    assert_eq!(fingerprint.len(), 95, "{fingerprint}");
    let extra = [
        ("security", security),
        ("trusted_certificate", &*fingerprint),
    ];
    try_connect(port, &extra).unwrap()
}

/// Makes an empty folder of its own for a test.
fn with_folder(fs: &dyn Vfs, name: &str, test: impl FnOnce(&VPath)) {
    let folder = fs.home().child(name);
    fs.create_dir(&folder).unwrap();
    test(&folder);
    fs.remove_dir(&folder).unwrap();
}

#[test]
#[ignore = "needs servers"]
fn unencrypted_with_list() {
    let fs = try_connect(VSFTPD, &[("security", "none")]).unwrap();
    assert_eq!(fs.label(), "ftp://tester@127.0.0.1:2121");
    with_folder(&*fs, "plain", |folder| conformance::check(&*fs, folder));
}

#[test]
#[ignore = "needs servers"]
fn owners_come_with_every_kind_of_list() {
    for port in [VSFTPD, MLSD] {
        let fs = try_connect(port, &[("security", "none")]).unwrap();
        with_folder(&*fs, "owners", |folder| {
            let inside = folder.child("a");
            fs.create_dir(&inside).unwrap();
            let entry = fs.list(folder).unwrap().remove(0);
            println!("{entry:?}");
            assert!(entry.owner.is_some() && entry.group.is_some(), "{entry:?}");
            fs.remove_dir(&inside).unwrap();
        });
    }
}

#[test]
#[ignore = "needs servers"]
fn explicit_tls_with_session_reuse() {
    let fs = connect_tls(VSFTPD, "explicit");
    assert_eq!(fs.label(), "ftps://tester@127.0.0.1:2121");
    with_folder(&*fs, "explicit", |folder| conformance::check(&*fs, folder));
}

#[test]
#[ignore = "needs servers"]
fn implicit_tls() {
    let fs = connect_tls(VSFTPD_IMPLICIT, "implicit");
    with_folder(&*fs, "implicit", |folder| conformance::check(&*fs, folder));
}

#[test]
#[ignore = "needs servers"]
fn servers_with_only_tls_1_3() {
    let fs = connect_tls(TLS13, "auto");
    assert!(fs.label().starts_with("ftps://"));
    with_folder(&*fs, "tls13", |folder| conformance::check(&*fs, folder));
}

#[test]
#[ignore = "needs servers"]
fn machine_listings() {
    let fs = try_connect(MLSD, &[]).unwrap();
    // The server has no TLS and the default setting puts up with that.
    assert!(fs.label().starts_with("ftp://"));
    assert!(fs.caps().has(Caps::SET_MODIFIED));
    with_folder(&*fs, "mlsd", |folder| conformance::check(&*fs, folder));
}

#[test]
#[ignore = "needs servers"]
fn servers_that_do_not_rename_onto_a_file() {
    let fs = try_connect(STRICT, &[]).unwrap();
    with_folder(&*fs, "strict", |folder| {
        conformance::check(&*fs, folder);

        // Without the new file, the old one must stay as it is.
        let (missing, file) = (folder.child("missing"), folder.child("file"));
        let options = WriteOptions::new(WriteMode::CreateNew);
        fs.open_write(&file, &options).unwrap().finish().unwrap();
        let refusal = fs.rename(&missing, &file, true).unwrap_err();
        assert_eq!(refusal.kind, ErrorKind::NotFound, "{refusal}");
        let names: Vec<_> = fs.list(folder).unwrap();
        assert_eq!(names.len(), 1, "{names:?}");
        assert_eq!(names[0].name, "file");
        fs.remove_file(&file).unwrap();
    });
}

#[test]
#[ignore = "needs servers"]
fn active_mode() {
    let fs = try_connect(VSFTPD, &[("security", "none"), ("active", "true")]).unwrap();
    with_folder(&*fs, "active", |folder| conformance::check(&*fs, folder));
}

#[test]
#[ignore = "needs servers"]
fn big5_names() {
    let fs = try_connect(BIG5, &[("encoding", "big5")]).unwrap();
    with_folder(&*fs, "big5 測試", |folder| {
        conformance::check(&*fs, folder);
        // Without the right encoding the name is odd, but works.
        let options = WriteOptions::new(WriteMode::CreateNew);
        let mut stream = fs.open_write(&folder.child("許功蓋"), &options).unwrap();
        stream.write_all(b"data").unwrap();
        stream.finish().unwrap();

        let wrong = try_connect(BIG5, &[]).unwrap();
        let home = wrong.home();
        let entries = wrong.list(&home).unwrap();
        let odd = entries
            .iter()
            .find(|entry| entry.name.starts_with("big5 "))
            .unwrap();
        let folder = home.child(&odd.name);
        let file = folder.child(&wrong.list(&folder).unwrap()[0].name);
        let mut data = String::new();
        wrong
            .open_read(&file, 0)
            .unwrap()
            .read_to_string(&mut data)
            .unwrap();
        assert_eq!(data, "data");
        wrong.remove_file(&file).unwrap();
    });
}

#[test]
#[ignore = "needs servers"]
fn wrong_password_and_missing_server() {
    let refusal = try_connect(MLSD, &[("password", "wrong")]).err().unwrap();
    assert_eq!(refusal.kind, ErrorKind::AuthFailed, "{refusal}");
    let refusal = try_connect("1", &[]).err().unwrap();
    assert_eq!(refusal.kind, ErrorKind::ConnectionFailed, "{refusal}");
    let refusal = try_connect(MLSD, &[("security", "explicit")])
        .err()
        .unwrap();
    assert_ne!(
        refusal.kind,
        ErrorKind::ConnectionFailed,
        "TLS is required: {refusal}"
    );
}

#[test]
#[ignore = "needs servers"]
fn starts_in_the_given_folder() {
    let fs = try_connect(VSFTPD, &[("security", "none"), ("path", "some/where")]).unwrap();
    assert_eq!(fs.home().as_str(), "/some/where");
}

/// `scripts/test-servers/hidden.sh` starts them.
#[test]
#[ignore = "needs servers"]
fn through_proxy_servers() {
    // Not even its name is known outside.
    let hidden = ("host", "hidden.example");
    let refusal = try_connect(MLSD, &[hidden]).err().unwrap();
    assert_eq!(refusal.kind, ErrorKind::ConnectionFailed, "{refusal}");

    let host = std::env::var("FERRO_TEST_SERVER").unwrap();
    for (scheme, port) in [("http", 3128), ("socks5h", 1080)] {
        let proxy = |password: &str| format!("{scheme}://tester:{password}@{host}:{port}");
        let refusal = try_connect(MLSD, &[hidden, ("proxy", &proxy("wrong"))]);
        let refusal = refusal.err().unwrap();
        assert_eq!(refusal.kind, ErrorKind::ConnectionFailed);
        let expected = "the user or the password is wrong";
        assert!(refusal.message.ends_with(expected), "{refusal}");

        let proxy = ("proxy", &*proxy("proxy-secret"));
        let refusal = try_connect(VSFTPD, &[hidden, proxy]).err().unwrap();
        assert_eq!(refusal.kind, ErrorKind::UntrustedCertificate, "{refusal}");
        let trusted = ("trusted_certificate", &*refusal.detail.unwrap());
        // Only one of them knows the command `EPSV`.
        for (port, extra) in [
            (VSFTPD, vec![hidden, proxy, trusted]),
            (STRICT, vec![hidden, proxy, ("active", "true")]),
        ] {
            let fs = try_connect(port, &extra).unwrap();
            with_folder(&*fs, "proxy", |folder| conformance::check(&*fs, folder));
        }
    }
}
