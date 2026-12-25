//! Uses cloud drives in the window.

mod common;
/// What the tests of the plugin use too.
#[cfg(target_os = "linux")]
#[expect(dead_code, reason = "they use more")]
#[path = "../../../plugins/rclone/tests/common/mod.rs"]
mod internet;

use common::{CTRL, Window};
use egui::Key;
use std::sync::Mutex;

/// Tests that use the variable below.
static BUSY: Mutex<()> = Mutex::new(());
const RCLONE: &str = "FERRO_RCLONE";

#[test]
fn the_program_says_how_to_get_rclone() {
    let _alone = BUSY.lock();
    let before = std::env::var_os(RCLONE);
    // SAFETY: the other test in this program waits.
    unsafe { std::env::set_var(RCLONE, "") };
    let mut window = Window::new(&[]);
    window.press_with(CTRL, Key::N);
    window.click("Cloud drives");
    assert!(
        window.has("Stay logged in, with the keyring of the system"),
        "{}",
        window.text()
    );
    window.picture("cloud-form");
    window.click_combo("Service");
    window.click("Dropbox");
    window.click("Connect");
    window.wait("the question", |w| w.has("rclone is needed"));
    window.picture("cloud-missing");
    window.answer("Try again");
    window.wait("the question", |w| w.has("rclone is needed"));
    window.answer("Cancel");
    assert!(!window.has("rclone is needed") && !window.has("Connect to a server"));

    // An address fills in the form.
    window.press_with(CTRL, Key::L);
    window.type_text("onedrive:/Photos");
    window.press(Key::Enter);
    window.picture("cloud-address");
    assert!(window.has("Connect to a server"), "{}", window.text());
    window.click("Connect");
    window.wait("the question", |w| w.has("rclone is needed"));
    window.answer("Cancel");
    if let Some(before) = before {
        // SAFETY: as above.
        unsafe { std::env::set_var(RCLONE, before) };
    }
}

#[test]
#[ignore = "needs rclone"]
#[cfg(target_os = "linux")]
fn files_go_to_google_drive_and_back() {
    use internet::{
        Internet,
        services::{DOCUMENT, FOLDER, Google, google, log_in},
    };
    let _alone = BUSY.lock();
    let mut there = Google {
        client: "mine".into(),
        drives: vec![("shared-1", "Friends")],
        ..Google::default()
    };
    there.add("root", "Photos", FOLDER, b"");
    there.add("root", "notes.txt", "text/plain", b"from far away");
    there.add("root", "report", DOCUMENT, b"");
    // The first time it breaks off.
    there.exports = 1;
    let internet = Internet::new(google(there));
    let mut window = Window::new(&[("here.txt", "from here")]);
    let (host, port) = internet.address.rsplit_once(':').unwrap();
    let host = host.trim_start_matches("http://");
    window.press_with(CTRL, Key::Comma);
    window.click_last("Network");
    window.click_combo("Proxy server");
    window.click("HTTP");
    for (label, text) in [("Address", host), ("Port", port)] {
        window.click_field(label);
        window.type_text(text);
    }
    window.press(Key::Escape);

    window.press_with(CTRL, Key::N);
    window.click("Cloud drives");
    window.click("Connect");
    window.wait("the question", |w| w.has("Client ID for Google Drive"));
    window.click_field("Client ID of your own");
    window.type_text("mine");
    window.click_field("Client secret");
    window.type_text("sesame");
    window.picture("cloud-client");
    window.answer("Log in");
    window.wait("the page", |w| w.has("Waiting for the browser…"));
    assert!(window.has("Log in to Google Drive"), "{}", window.text());
    window.picture("cloud-login");
    let pages = window.programs.pages.lock().unwrap().clone().unwrap();
    let login = log_in(&pages[0], true);
    assert!(login.contains("client_id=mine"), "{login}");
    window.wait("the question", |w| w.has("Which drive?"));
    window.picture("cloud-drives");
    window.answer("Continue");
    window.wait("the files", |w| w.has("notes.txt"));
    assert!(window.has("Disconnect Google Drive"), "{}", window.text());
    window.picture("cloud-files");

    // The login is in the keyring and nowhere else.
    let secrets = window.secrets.0.lock().unwrap().values().next().cloned();
    let secrets = secrets.unwrap();
    assert!(
        secrets.contains("refresh-1") && secrets.contains("sesame"),
        "{secrets}"
    );
    let sites = window.read("config/sites.json");
    assert!(
        !sites.contains("refresh") && !sites.contains("sesame"),
        "{sites}"
    );
    let mut window = window.restart();
    window.click("Google Drive");
    window.wait("the files", |w| w.has("notes.txt"));
    assert_eq!(
        window.programs.pages.lock().unwrap().as_deref(),
        Some(&[][..])
    );

    let copy = |window: &mut Window, name: &str| {
        window.click(name);
        window.press(Key::F5);
        window.press(Key::Enter);
        window.settle();
    };
    copy(&mut window, "notes.txt");
    copy(&mut window, "report.docx");
    assert_eq!(window.read("right/notes.txt"), "from far away");
    assert_eq!(window.read("right/report.docx"), "exported");
}
