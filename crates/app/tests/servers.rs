//! Connecting to servers. The example plugin plays the server, and is loaded
//! like any other plugin. Tests with real servers are run by
//! `scripts/integration-tests.sh`.

mod common;

use common::{CTRL, SHIFT, Window};
use egui::Key;
use std::fs;

/// Opens the form for a new server of the example plugin.
fn open_form(window: &mut Window) {
    window.press_with(CTRL, Key::N);
    assert!(window.has("Connect to a server"), "{}", window.text());
    if window.has("Memory") {
        window.click("Memory");
    }
}

#[test]
fn a_server_is_used_like_a_folder() {
    let mut window = Window::new(&[("folder/a.txt", "text"), ("b.txt", "b")]);
    open_form(&mut window);
    window.type_text("like-a-folder");
    window.picture("connect");
    window.press(Key::Enter);
    assert_eq!(window.names(0), [""; 0], "{}", window.text());
    assert!(window.has("Disconnect Network"));

    // From this computer to the server.
    window.press(Key::F7);
    window.type_text("new");
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["new"]);
    window.press_with(CTRL, Key::U);
    let left = window.path("left");
    window.press(Key::Tab);
    window.press(Key::Tab);
    window.press_with(CTRL, Key::L);
    window.type_text(&format!("file://{}", left.display()));
    window.press(Key::Enter);
    window.press_with(CTRL, Key::A);
    window.press(Key::F5);
    window.press(Key::Enter);
    assert_eq!(
        window.names(1),
        ["folder", "new", "b.txt"],
        "{}",
        window.text()
    );

    // And back, under another name.
    window.press(Key::Tab);
    window.select("folder");
    window.press(Key::F6);
    window.press(Key::Tab);
    window.press_with(CTRL, Key::A);
    window.type_text("returned");
    window.press(Key::Enter);
    assert_eq!(window.read("left/returned/a.txt"), "text");
    assert_eq!(window.names(1), ["new", "b.txt"]);

    window.select("b.txt");
    window.press(Key::F3);
    assert!(window.has("b"));
    window.press(Key::Escape);
    window.press_with(SHIFT, Key::Delete);
    window.press(Key::Enter);
    assert_eq!(window.names(1), ["new"]);

    window.click("Disconnect Network");
    assert!(!window.has("Disconnect Network"));
    assert_ne!(window.names(1), ["new"], "the pane goes home");
}

#[test]
fn connections_and_passwords_are_kept() {
    let mut window = Window::new(&[]);
    open_form(&mut window);
    window.type_text("kept");
    window.press(Key::Tab);
    window.type_text("geheim");
    window.click_field("Name (optional)");
    window.type_text("My server");
    window.click("Keep the password in the keyring of the system");
    window.press(Key::Enter);
    window.wait("the connection", |w| w.has("Disconnect My server"));
    assert!(!window.has("Connect to a server"), "{}", window.text());
    let sites = window.read("config/sites.json");
    assert!(sites.contains("My server") && !sites.contains("geheim"));

    let mut window = window.restart();
    assert!(window.has("My server") && !window.has("Disconnect My server"));
    window.click("My server");
    window.wait("the connection", |w| w.has("Disconnect My server"));
    window.click("Disconnect My server");

    // Without the right password the form comes back.
    let site = *window.secrets.0.lock().unwrap().keys().next().unwrap();
    let wrong = r#"{"password":"wrong"}"#.to_owned();
    window.secrets.0.lock().unwrap().insert(site, wrong);
    window.click("My server");
    assert!(
        window.has("User name or password is wrong."),
        "{}",
        window.text()
    );
    window.picture("connect-refused");
    window.type_text("geheim");
    window.press(Key::Enter);
    window.wait("the connection", |w| w.has("Disconnect My server"));
    let kept = window.secrets.0.lock().unwrap()[&site].clone();
    assert_eq!(kept, r#"{"password":"geheim"}"#);
}

#[test]
fn servers_are_edited_and_removed() {
    let mut window = Window::new(&[]);
    open_form(&mut window);
    window.type_text("edited");
    window.click("Keep the password in the keyring of the system");
    window.press(Key::Enter);
    window.wait("the connection", |w| w.has("Disconnect Network"));
    window.click("Disconnect Network");

    window.right_click_last("Network");
    window.click("Edit…");
    window.click_field("Name (optional)");
    window.type_text("Renamed");
    window.answer("Save");
    assert!(window.has("Renamed"), "{}", window.text());

    window.right_click_last("Renamed");
    window.click("Remove");
    assert!(window.has("Remove Renamed from the list?"));
    window.answer("Remove");
    assert!(!window.has("Renamed"));
    assert_eq!(window.read("config/sites.json"), "[]");
    assert!(window.secrets.0.lock().unwrap().is_empty());
}

#[test]
fn addresses_can_be_typed() {
    let mut window = Window::new(&[]);
    window.press_with(CTRL, Key::L);
    window.type_text("mem://");
    window.press(Key::Enter);
    assert!(window.has("Connect to a server"), "{}", window.text());
    window.type_text("typed");
    window.press(Key::Enter);
    window.press(Key::F7);
    window.type_text("there");
    window.press(Key::Enter);
    let home = format!("file://{}", window.path("left").display());
    for (place, names) in [
        (&*home, &[""; 0][..]),
        ("mem://typed/", &["there"]),
        ("mem://typed/there", &[]),
    ] {
        window.press_with(CTRL, Key::L);
        window.type_text(place);
        window.press(Key::Enter);
        assert_eq!(window.names(0), names, "{place}");
    }
}

/// The whole way over a server with TLS and a certificate nobody has signed.
#[test]
#[ignore = "needs servers"]
fn ftp_with_tls() {
    let host = std::env::var("FERRO_TEST_SERVER").expect("run scripts/integration-tests.sh");
    let mut window = Window::new(&[("文件.txt", "over the wire")]);
    window.press_with(CTRL, Key::L);
    window.type_text(&format!("ftp://tester@{host}:2121/"));
    window.press(Key::Enter);
    window.type_text("not-a-secret");
    window.press(Key::Enter);
    assert!(
        window.has("The certificate of the server is not trusted."),
        "{}",
        window.text()
    );
    window.picture("certificate");
    window.answer("Trust and connect");
    let title = format!("tester@{host}");
    let button = format!("Disconnect {title}");
    window.wait("the connection", |w| w.has(&button));

    window.press(Key::F7);
    window.type_text("e2e 測試");
    window.press(Key::Enter);
    window.press(Key::Enter);
    window.press_with(CTRL, Key::U);
    let left = window.path("left");
    window.press_with(CTRL, Key::L);
    window.type_text(&format!("file://{}", left.display()));
    window.press(Key::Enter);
    window.select("文件.txt");
    window.press(Key::F5);
    window.press(Key::Enter);
    assert_eq!(window.names(1), ["文件.txt"]);

    window.press(Key::Tab);
    window.select("文件.txt");
    window.press(Key::F4);
    window.type_text("changed ");
    window.press_with(CTRL, Key::S);
    window.press(Key::Escape);
    window.press(Key::F6);
    window.press(Key::Tab);
    window.press_with(CTRL, Key::A);
    window.type_text("back.txt");
    window.press(Key::Enter);
    let content = fs::read_to_string(window.path("left/back.txt")).unwrap();
    assert_eq!(content, "changed over the wire");

    window.press(Key::Backspace);
    window.press(Key::F8);
    window.press(Key::Enter);
    assert!(!window.names(1).contains(&"e2e 測試".into()));

    // The certificate is known from now on.
    window.click(&button);
    window.click(&title);
    window.type_text("not-a-secret");
    window.press(Key::Enter);
    window.wait("the connection", |w| w.has(&button));
}

#[test]
#[ignore = "needs servers"]
fn samba_share() {
    let host = std::env::var("FERRO_TEST_SERVER").expect("run scripts/integration-tests.sh");
    let mut window = Window::new(&[("folder/a.txt", "over the wire")]);
    window.press_with(CTRL, Key::L);
    window.type_text(&format!("smb://tester@{host}:4455/files"));
    window.press(Key::Enter);
    window.type_text("not-a-secret");
    window.press(Key::Enter);
    let button = format!("Disconnect tester@{host}");
    window.wait("the connection", |w| w.has(&button));

    window.press(Key::F7);
    window.type_text("e2e samba");
    window.press(Key::Enter);
    window.press(Key::Enter);
    window.press_with(CTRL, Key::U);
    let left = window.path("left");
    window.press_with(CTRL, Key::L);
    window.type_text(&format!("file://{}", left.display()));
    window.press(Key::Enter);
    window.select("folder");
    window.press(Key::F6);
    window.press(Key::Enter);
    assert_eq!(window.names(1), ["folder"], "{}", window.text());
    assert!(!window.path("left/folder").exists());

    window.press(Key::Tab);
    window.select("folder");
    window.press(Key::F5);
    window.press(Key::Enter);
    assert_eq!(window.read("left/folder/a.txt"), "over the wire");
    window.press(Key::Backspace);
    window.press_with(SHIFT, Key::Delete);
    window.press(Key::Enter);
    assert!(!window.names(1).contains(&"e2e samba".into()));
}
