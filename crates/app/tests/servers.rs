//! Connecting to servers. The example plugin plays the server, and is loaded
//! like any other plugin. Tests with real servers are run by
//! `scripts/integration-tests.sh`.

mod common;

use common::{ALT, CTRL, CTRL_SHIFT, SHIFT, Window, zip};
use egui::{Key, pos2};
#[cfg(unix)]
use ferro_app::settings::Settings;
use ferro_app::toolbar::Item;
#[cfg(unix)]
use ferro_vfs::{WriteMode, WriteOptions};
use std::{
    fs,
    io::{Read, Write},
};

/// Copies the file under the cursor to a server with room for 20 bytes, on which
/// there is another file with this name.
fn overwrite_on_a_full_server(name: &str) -> Window {
    let files = [("a.txt", "12 new bytes"), ("old/a.txt", "10 old ones")];
    let mut window = Window::new(&files);
    window.press(Key::Tab);
    open_form(&mut window);
    window.type_text(name);
    window.click_field("Size in bytes, or empty");
    window.type_text("20");
    window.press(Key::Enter);
    window.press(Key::Tab);
    window.double_click("old");
    window.select("a.txt");
    window.press(Key::F5);
    window.press(Key::Enter);
    assert_eq!(window.names(1), ["a.txt"], "{}", window.text());

    window.press(Key::Backspace);
    window.select("a.txt");
    window.press(Key::F5);
    window.harness_press(Key::Enter);
    window.wait("a conflict", |w| w.has("“a.txt” exists already"));
    window.harness_answer("Overwrite");
    window.wait("a question", |w| {
        w.has("How should “a.txt” be overwritten?")
    });
    assert!(
        window.has("12 B are needed, 9 B are free."),
        "{}",
        window.text()
    );
    window
}

/// Size of the file on the server, as the right pane shows it.
fn size_on_the_server(window: &mut Window) -> u64 {
    let entries = window.app().panes[1].tab().entries();
    entries.iter().map(|entry| entry.size).sum()
}

#[test]
fn too_little_space_is_noticed_before_overwriting() {
    let mut window = overwrite_on_a_full_server("full-directly");
    window.picture("overwrite-full");
    window.harness_answer("Check again");
    window.wait("the same question", |w| {
        w.has("How should “a.txt” be overwritten?")
    });
    window.harness_answer("Overwrite directly");
    window.settle();
    assert_eq!(size_on_the_server(&mut window), 12);

    let mut window = overwrite_on_a_full_server("full-safely");
    window.harness_answer("Overwrite safely");
    window.wait("a complaint", |w| w.has("“a.txt” failed"));
    let text = window.text();
    assert!(
        text.contains("There is not enough room on the server, in mem://full-safely/"),
        "{text}"
    );
    assert!(text.contains("12 B are needed. 9 B are free."), "{text}");
    window.harness_answer("Skip");
    window.settle();
    assert_eq!(size_on_the_server(&mut window), 11);
}

/// Opens the form for a new server of the example plugin.
fn open_form(window: &mut Window) {
    window.press_with(CTRL, Key::N);
    assert!(window.has("Connect to a server"), "{}", window.text());
    if window.has("Memory") {
        window.click("Memory");
    }
}

#[test]
fn the_history_leads_to_servers_and_archives() {
    let mut window = Window::new(&[]);
    let archive = zip(&[("inner/b.txt", b"b")]);
    fs::write(window.path("left/a.zip"), archive).unwrap();
    window.press_with(CTRL, Key::R);
    window.double_click("a.zip");
    window.double_click("inner");
    window.select("b.txt");
    window.press(Key::F3);
    window.press(Key::Escape);
    let left = window.path("left");
    window.press_with(CTRL, Key::L);
    window.type_text(left.to_str().unwrap());
    window.press(Key::Enter);
    window.press_with(ALT, Key::ArrowDown);
    window.type_text("b.txt");
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["b.txt"]);
    assert_eq!(window.cursor(), "b.txt");

    open_form(&mut window);
    window.type_text("history");
    window.press(Key::Enter);
    window.press(Key::F7);
    window.type_text("far away");
    window.press(Key::Enter);
    window.double_click("far away");
    window.press(Key::F7);
    window.type_text("found");
    window.press(Key::Enter);
    window.click("Disconnect Memory");
    assert!(!window.has("found"));
    // It connects again.
    window.press_with(ALT, Key::ArrowDown);
    window.type_text("far away");
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["found"], "{}", window.text());
}

#[test]
fn a_server_is_used_like_a_folder() {
    let mut window = Window::new(&[("folder/a.txt", "text"), ("b.txt", "b")]);
    open_form(&mut window);
    window.type_text("like-a-folder");
    window.picture("connect");
    window.press(Key::Enter);
    assert_eq!(window.names(0), [""; 0], "{}", window.text());
    assert!(window.has("Disconnect Memory"));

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

    window.click("Disconnect Memory");
    assert!(!window.has("Disconnect Memory"));
    assert_ne!(window.names(1), ["new"], "the pane goes home");
}

#[test]
fn the_dialog_of_the_system_gets_a_copy() {
    let mut window = Window::new(&[("a.txt", "text")]);
    window.press(Key::Tab);
    open_form(&mut window);
    window.type_text("choosing");
    window.press(Key::Enter);
    window.press(Key::Tab);
    window.select("a.txt");
    window.press(Key::F5);
    window.press(Key::Enter);
    window.press(Key::Tab);
    window.select("a.txt");
    window.press_with(SHIFT, Key::Enter);
    window.answer("Choose another app…");
    let asked = |window: &Window| window.programs.asked.lock().unwrap().clone().unwrap();
    window.wait("the dialog", |w| !asked(w).is_empty());
    let copy = &asked(&window)[0];
    assert_eq!(copy.file_name().unwrap(), "a.txt");
    assert_eq!(fs::read_to_string(copy).unwrap(), "text");

    // What the chosen program does is noticed.
    fs::write(copy, "text and more").unwrap();
    window.wait("a question", |w| w.has("Upload the changes to “a.txt”?"));
    window.click("Upload");
    assert_eq!(size_on_the_server(&mut window), 13);
}

#[test]
#[cfg(unix)]
fn changes_of_other_programs_go_back_to_the_server() {
    let notes = tempfile::tempdir().unwrap();
    let note = notes.path().join("file");
    let script = r#"printf " more" >> "$1"; printf %s "$1" > "$0""#;
    let settings = Settings {
        editor: format!("sh -c '{script}' {}", note.display()),
        ..Settings::default()
    };
    let mut window = Window::with_settings(&[("a.txt", "text")], settings);
    window.press(Key::Tab);
    open_form(&mut window);
    window.type_text("editing");
    window.press(Key::Enter);
    window.press(Key::Tab);
    window.select("a.txt");
    window.press(Key::F5);
    window.press(Key::Enter);
    window.press(Key::Tab);
    window.select("a.txt");
    assert_eq!(size_on_the_server(&mut window), 4);

    // The program gets a copy and changes it.
    const QUESTION: &str = "Upload the changes to “a.txt”?";
    window.press(Key::F4);
    window.wait("a question", |w| w.has(QUESTION));
    window.picture("upload");
    window.click("Don't upload");
    assert_eq!(size_on_the_server(&mut window), 4);
    assert!(!window.has(QUESTION));

    // It is still at work.
    let copy = std::path::PathBuf::from(fs::read_to_string(note).unwrap());
    assert!(copy.ends_with("a.txt"));
    assert_eq!(fs::read_to_string(&copy).unwrap(), "text more");
    fs::write(&copy, "text more and more").unwrap();
    window.wait("a question", |w| w.has(QUESTION));
    window.click("Upload");
    assert_eq!(size_on_the_server(&mut window), 18);
    fs::write(&copy, "text more and more again").unwrap();
    window.wait("a question", |w| w.has(QUESTION));
    window.click("Upload");
    assert_eq!(size_on_the_server(&mut window), 24);

    // Somebody else changes the original.
    fs::write(&copy, "mine").unwrap();
    window.wait("a question", |w| w.has(QUESTION));
    let place = window.app().panes[1].tab().location.clone();
    let options = WriteOptions::new(WriteMode::Overwrite);
    let path = place.path.child("a.txt");
    let mut stream = place.fs.open_write(&path, &options).unwrap();
    stream.write_all(b"of somebody").unwrap();
    stream.finish().unwrap();
    window.harness_answer("Upload");
    window.wait("a conflict", |w| w.has("“a.txt” exists already"));
    window.harness_answer("Overwrite");
    window.settle();
    assert_eq!(size_on_the_server(&mut window), 4);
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
fn plugins_ask_before_they_go_on() {
    const WORDS: &str = "There is nothing with this name yet:";
    let connect = |window: &mut Window| {
        open_form(window);
        window.type_text("questions");
        window.click("More options");
        window.click("Ask before creating it");
        window.click("Connect");
        assert!(window.has("Unknown name"), "{}", window.text());
        assert!(window.has(WORDS) && window.has("questions"));
        assert!(!window.has("Name (optional)"));
    };
    let mut window = Window::new(&[]);
    connect(&mut window);
    window.picture("question");
    // This needs more than Enter.
    window.press(Key::Enter);
    assert!(window.has(WORDS));
    window.answer("Cancel");
    assert!(!window.has(WORDS) && !window.has("Disconnect Memory"));
    assert!(!window.has("Connect to a server"));

    // Nothing was created, so the same question comes again, but only once.
    connect(&mut window);
    window.answer("Create it");
    window.wait("the connection", |w| w.has("Disconnect Memory"));
    let sites = window.read("config/sites.json");
    assert!(sites.contains(r#""confirmed": "questions""#), "{sites}");
}

/// Opens an address like a browser.
fn visit(address: &str) {
    let rest = address.strip_prefix("http://").unwrap();
    let (host, target) = rest.split_once('/').unwrap();
    let mut stream = std::net::TcpStream::connect(host).unwrap();
    write!(stream, "GET /{target} HTTP/1.1\r\n\r\n").unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 200 "), "{answer}");
}

#[test]
fn plugins_can_log_in_with_the_browser() {
    const WAITING: &str = "Waiting for the browser…";
    let connect = |window: &mut Window| {
        open_form(window);
        window.type_text("browsing");
        window.click_field("Name (optional)");
        window.type_text("My server");
        window.click("More options");
        window.click("Log in with the browser");
        window.click("Connect");
        window.wait("the page", |w| w.has(WAITING));
        assert!(window.has("Log in to browsing"), "{}", window.text());
    };
    let pages = |window: &Window| window.programs.pages.lock().unwrap().clone().unwrap();
    let mut window = Window::new(&[]);
    connect(&mut window);
    window.picture("browser");
    window.click("Open the page again");
    let opened = pages(&window);
    assert!(opened.len() == 2 && opened[0] == opened[1], "{opened:?}");
    window.answer("Cancel");
    assert!(!window.has(WAITING) && !window.has("Connect to a server"));
    assert!(!window.has("Disconnect My server"));

    connect(&mut window);
    window.click("Keep the password in the keyring of the system");
    visit(&pages(&window)[2]);
    window.wait("the connection", |w| w.has("Disconnect My server"));
    let kept = |window: &Window| window.secrets.0.lock().unwrap().values().next().cloned();
    let first = kept(&window).unwrap();
    assert!(first.contains(r#""ticket":""#), "{first}");
    assert!(!window.read("config/sites.json").contains("ticket"));

    // The ticket is good for the next time, and then replaced.
    let mut window = window.restart();
    window.click("My server");
    window.wait("the connection", |w| w.has("Disconnect My server"));
    assert!(pages(&window).is_empty());
    let second = kept(&window).unwrap();
    assert!(second.contains(r#""ticket":""#) && second != first);
    window.click("Disconnect My server");

    // The old one is worthless.
    for secret in window.secrets.0.lock().unwrap().values_mut() {
        secret.clone_from(&first);
    }
    *window.programs.pages.lock().unwrap() = None;
    window.click("My server");
    window.wait("the page", |w| w.has(WAITING));
    window.wait("the failure", |w| w.has("The browser cannot be opened"));
    *window.programs.pages.lock().unwrap() = Some(Vec::new());
    window.click("Open the page again");
    visit(&pages(&window)[0]);
    window.wait("the connection", |w| w.has("Disconnect My server"));
    let third = kept(&window).unwrap();
    assert!(third != first && third != second, "{third}");
}

#[test]
fn passwords_are_asked_for_when_they_are_needed() {
    let mut window = Window::new(&[]);
    open_form(&mut window);
    window.type_text("asking");
    window.press(Key::Tab);
    window.type_text("geheim");
    window.click_field("Name (optional)");
    window.type_text("My server");
    window.press(Key::Enter);
    window.click("Disconnect My server");

    // The password was not kept.
    window.click("My server");
    assert!(window.has("Password needed"), "{}", window.text());
    window.type_text("wrong");
    window.press(Key::Enter);
    assert!(window.has("User name or password is wrong."));
    // The form shows what was typed.
    window.press_with(CTRL, Key::A);
    window.press(Key::Delete);
    window.press(Key::Enter);
    assert!(window.has("Password needed"), "{}", window.text());
    window.type_text("geheim");
    window.click("Keep the password in the keyring of the system");
    window.picture("question-password");
    window.answer("Continue");
    window.wait("the connection", |w| w.has("Disconnect My server"));
    let kept = window.secrets.0.lock().unwrap().values().next().cloned();
    assert_eq!(kept.as_deref(), Some(r#"{"password":"geheim"}"#));

    let mut window = window.restart();
    window.click("My server");
    window.wait("the connection", |w| w.has("Disconnect My server"));
}

#[test]
fn servers_are_edited_and_removed() {
    let mut window = Window::new(&[]);
    open_form(&mut window);
    window.type_text("edited");
    window.click("Keep the password in the keyring of the system");
    window.press(Key::Enter);
    window.wait("the connection", |w| w.has("Disconnect Memory"));
    window.click("Disconnect Memory");

    window.right_click_last("Memory");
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
    let host = server();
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

    synchronise(&mut window);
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

/// Everything the user has to decide comes up while connecting, and only once.
#[test]
#[ignore = "needs servers"]
fn sftp_asks_what_it_needs() {
    let host = server();
    let mut window = Window::new(&[]);
    window.press_with(CTRL, Key::L);
    window.type_text(&format!("sftp://tester@{host}:2242/"));
    window.press(Key::Enter);
    if window.has("Connect to a server") {
        window.press(Key::Enter);
    }
    assert!(window.has("Unknown server"), "{}", window.text());
    window.picture("unknown-server");
    window.answer("Trust and connect");
    let title = format!("tester@{host}");
    assert!(
        window.has(&format!("Log in as {title}")),
        "{}",
        window.text()
    );
    window.type_text("not-a-secret");
    window.picture("sftp-password");
    window.press(Key::Enter);
    let button = format!("Disconnect {title}");
    window.wait("the connection", |w| w.has(&button));
    let sites = window.read("config/sites.json");
    assert!(sites.contains("ssh-ed25519 SHA256:"), "{sites}");
    assert!(!sites.contains("not-a-secret"));

    // The server is known from now on.
    window.click(&button);
    window.click(&title);
    window.type_text("not-a-secret");
    window.press(Key::Enter);
    window.wait("the connection", |w| w.has(&button));
}

/// The certificate and the login are both asked for.
#[test]
#[ignore = "needs servers"]
fn webdav_with_an_unknown_certificate() {
    let host = server();
    let mut window = Window::new(&[("文件.txt", "over the wire")]);
    window.press_with(CTRL, Key::L);
    window.type_text(&format!("https://{host}:8443/dav"));
    window.press(Key::Enter);
    window.picture("webdav-form");
    window.press(Key::Enter);
    assert!(
        window.has("The certificate of the server is not trusted."),
        "{}",
        window.text()
    );
    window.answer("Trust and connect");
    assert!(
        window.has(&format!("Log in to {host}")),
        "{}",
        window.text()
    );
    window.type_text("tester");
    window.press(Key::Tab);
    window.type_text("not-a-secret");
    window.picture("webdav-login");
    window.press(Key::Enter);
    let button = format!("Disconnect tester@{host}");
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
    window.press(Key::Backspace);
    window.press(Key::F8);
    window.press(Key::Enter);
    assert!(!window.names(1).contains(&"e2e 測試".into()));
}

/// Connects to a server, and moves, searches and copies a folder there.
fn use_server(address: &str, title: &str, password: Option<&str>) {
    let mut window = Window::new(&[
        ("folder/a.txt", "over the wire"),
        ("folder/deep/b.txt", "something else"),
    ]);
    let archive = zip(&[("docs/a.txt", b"from an archive")]);
    fs::write(window.path("left/folder/files.zip"), archive).unwrap();
    window.press_with(CTRL, Key::L);
    window.type_text(address);
    window.press(Key::Enter);
    let button = format!("Disconnect {title}");
    if let Some(password) = password {
        // SFTP looks at the server before it asks for a password.
        if address.starts_with("sftp") {
            window.press(Key::Enter);
            window.answer("Trust and connect");
        }
        window.type_text(password);
    }
    window.press(Key::Enter);
    window.wait("the connection", |w| w.has(&button));

    let folder = format!("e2e {}", address.split(':').next().unwrap());
    window.press(Key::F7);
    window.type_text(&folder);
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
    window.press_with(ALT, Key::F7);
    window.type_text("*.txt");
    window.press(Key::Tab);
    window.type_text("ELSE");
    window.press(Key::Enter);
    window.wait("the result", |w| w.has("b.txt"));
    assert!(!window.has("a.txt"), "{}", window.text());
    window.press(Key::Escape);

    window.select("folder");
    window.press(Key::Enter);
    window.select("files.zip");
    window.press(Key::Enter);
    window.select("docs");
    window.press(Key::F5);
    window.press(Key::Enter);
    assert_eq!(window.read("left/docs/a.txt"), "from an archive");
    window.press(Key::Backspace);
    window.press(Key::Backspace);

    window.select("folder");
    window.press(Key::F5);
    window.press(Key::Enter);
    assert_eq!(window.read("left/folder/a.txt"), "over the wire");
    assert_eq!(window.read("left/folder/deep/b.txt"), "something else");

    // New archives go to the server right away.
    for name in ["new.zip", "new.7z"] {
        window.press(Key::Tab);
        window.select("folder");
        window.press_with(ALT, Key::F5);
        window.type_text(name);
        window.press(Key::Enter);
        window.press(Key::Tab);
        window.select(name);
        assert_eq!(window.names(1), ["folder", name], "{}", window.text());
        window.press(Key::Enter);
        assert_eq!(window.names(1), ["folder"], "{}", window.text());
        window.select("folder");
        window.press(Key::Enter);
        window.select("a.txt");
        window.press(Key::F3);
        assert!(window.text().contains("over the wire"), "{}", window.text());
        window.press(Key::Escape);
        if name == "new.zip" {
            // It can be changed where it is.
            window.press(Key::F7);
            window.type_text("made there");
            window.press(Key::Enter);
            window.select("a.txt");
            window.press(Key::F8);
            window.press(Key::Enter);
            let names = ["deep", "made there", "files.zip"];
            assert_eq!(window.names(1), names, "{}", window.text());
        }
        window.press(Key::Backspace);
        window.press(Key::Backspace);
        window.press_with(SHIFT, Key::Delete);
        window.press(Key::Enter);
    }
    synchronise(&mut window);
    window.press(Key::Backspace);
    window.press_with(SHIFT, Key::Delete);
    window.press(Key::Enter);
    assert!(!window.names(1).contains(&folder));
}

/// Makes a folder on the server like one of this computer, first an empty one and then one
/// with other files. The right pane shows a folder of the server, and is active.
fn synchronise(window: &mut Window) {
    window.press(Key::F7);
    window.type_text("sync");
    window.press(Key::Enter);
    window.press(Key::Enter);
    let folder = window.path("left/to sync");
    fs::create_dir_all(folder.join("deep")).unwrap();
    fs::write(folder.join("a.txt"), "one").unwrap();
    fs::write(folder.join("deep/b.txt"), "two").unwrap();
    window.press(Key::Tab);
    window.press_with(CTRL, Key::L);
    window.type_text(&format!("file://{}", folder.display()));
    window.press(Key::Enter);
    window.press_with(CTRL_SHIFT, Key::S);
    assert!(
        window.has("deep/b.txt: Copy to the right"),
        "{}",
        window.text()
    );
    window.press_with(CTRL, Key::Enter);
    window.answer("Synchronise");
    window.settle();
    // Even if the server does not know when the files were changed.
    let done = "Both folders have the same files";
    window.press_with(CTRL_SHIFT, Key::S);
    assert!(window.has(done), "{}", window.text());
    window.press(Key::Escape);

    fs::write(folder.join("a.txt"), "changed").unwrap();
    fs::remove_dir_all(folder.join("deep")).unwrap();
    window.press_with(CTRL_SHIFT, Key::S);
    window.click_combo("Direction");
    window.click("Make right like left");
    assert!(window.has("a.txt: Copy to the right"), "{}", window.text());
    assert!(window.has("deep/b.txt: Delete on the right"));
    window.press_with(CTRL, Key::Enter);
    window.answer("Synchronise");
    window.settle();
    assert_eq!(window.names(1), ["a.txt"]);
    window.press_with(CTRL_SHIFT, Key::S);
    window.click("Compare contents");
    window.click("Compare again");
    assert!(window.has(done), "{}", window.text());
    window.press(Key::Escape);

    window.press(Key::Backspace);
    window.press(Key::Tab);
    window.press(Key::Backspace);
    window.select("sync");
    window.press_with(SHIFT, Key::Delete);
    window.press(Key::Enter);
    assert!(!window.names(1).contains(&"sync".into()));
}

/// Where the servers of `scripts/test-servers` are.
fn server() -> String {
    std::env::var("FERRO_TEST_SERVER").expect("run scripts/integration-tests.sh")
}

#[test]
#[ignore = "needs servers"]
fn samba_share() {
    let title = format!("tester@{}", server());
    let address = format!("smb://{title}:4455/files");
    use_server(&address, &title, Some("not-a-secret"));
}

#[test]
#[ignore = "needs servers"]
fn sftp_server() {
    let title = format!("tester@{}", server());
    let address = format!("sftp://{title}:2242/home/tester");
    use_server(&address, &title, Some("not-a-secret"));
}

#[test]
#[ignore = "needs servers"]
fn nfs_export() {
    let title = server();
    use_server(&format!("nfs://{title}:20490/open"), &title, None);
}

#[test]
#[ignore = "needs servers"]
fn webdav_server() {
    let title = format!("tester@{}", server());
    let address = format!("http://{title}:8480/dav");
    use_server(&address, &title, Some("not-a-secret"));
}

#[test]
#[ignore = "needs servers"]
fn s3_storage() {
    let title = format!("tester@{}", server());
    let address = format!("s3+http://{title}:7070/files");
    use_server(&address, &title, Some("not-a-secret"));
}

#[test]
#[ignore = "needs servers"]
fn s3_storage_with_another_region() {
    let title = format!("GK000000000000000000000001@{}", server());
    let address = format!("s3+http://{title}:3900/files");
    use_server(&address, &title, Some(&format!("{:064}", 1)));
}

/// Other plugins know such addresses too, but this one was chosen.
#[test]
#[ignore = "needs servers"]
fn buckets_are_listed_if_none_is_given() {
    let host = server();
    let mut window = Window::new(&[]);
    window.press_with(CTRL, Key::N);
    window.click("S3");
    window.click("More options");
    window.click_field("Address (empty for Amazon)");
    window.picture("s3-form");
    window.type_text(&format!("http://{host}:7070"));
    window.click_field("Access key");
    window.type_text("tester");
    window.click_field("Secret key");
    window.type_text("not-a-secret");
    window.press(Key::Enter);
    let button = format!("Disconnect tester@{host}");
    window.wait("the connection", |w| w.has(&button));
    assert_eq!(window.names(0), ["files", "small"]);
    window.double_click("small");
    assert_eq!(window.names(0), [""; 0]);
    window.picture("s3-buckets");
    window.press(Key::Backspace);
    window.press(Key::F7);
    window.type_text("e2e-bucket");
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["e2e-bucket", "files", "small"]);
    window.select("e2e-bucket");
    window.press_with(SHIFT, Key::Delete);
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["files", "small"]);
}

#[test]
fn other_programs_do_not_see_files_of_servers() {
    let mut window = Window::new(&[]);
    window.app().settings.toolbar_items = Some(vec![Item::Program {
        line: "no-such-program {files}".into(),
        title: "Show".into(),
        icon: String::new(),
    }]);
    open_form(&mut window);
    window.type_text("programs");
    window.press(Key::Enter);
    window.click("Show");
    assert!(
        window.text().contains("not on servers"),
        "{}",
        window.text()
    );
}

#[test]
fn files_of_servers_stay_in_the_window() {
    let mut window = Window::new(&[("a.txt", "a"), ("sub/", "")]);
    window.press(Key::Tab);
    open_form(&mut window);
    window.type_text("dragging");
    window.press(Key::Enter);
    window.press(Key::Tab);
    window.select("a.txt");
    window.press(Key::F5);
    window.press(Key::Enter);
    assert_eq!(window.names(1), ["a.txt"], "{}", window.text());
    window.press(Key::Tab);

    // Only the pane with the server has the file now.
    fs::remove_file(window.path("left/a.txt")).unwrap();
    window.wait("only one file", |w| w.names(0) == ["sub"]);
    let outside = pos2(-30.0, 300.0);
    window.hold("a.txt", outside, 3);
    assert!(window.others.taken.lock().unwrap().is_empty());
    // It can still come back.
    window.drop_at(window.place_of("sub").center());
    assert!(window.has("Copy “a.txt”"), "{}", window.text());
}

/// Opens the settings for the network and fills in the form, but for the password.
fn set_proxy(window: &mut Window, kind: &str, fields: &[(&str, &str)]) {
    window.press_with(CTRL, Key::Comma);
    window.click_last("Network");
    window.click_combo("Proxy server");
    window.click(kind);
    for (label, text) in fields {
        window.click_field(label);
        window.type_text(text);
    }
}

const PROXY_USER: &str = "User, or empty if everybody may pass";

#[test]
fn the_password_of_a_proxy_server_is_kept_by_the_system() {
    let mut window = Window::new(&[]);
    let fields = [
        ("Address", "proxy.example"),
        ("Port", "31x28"),
        (PROXY_USER, "me"),
        ("Password", "sesame"),
    ];
    set_proxy(&mut window, "HTTP", &fields);
    window.picture("proxy");
    let saved = |window: &Window| window.secrets.0.lock().unwrap().values().cloned().collect();
    let secrets: Vec<String> = saved(&window);
    assert!(secrets.is_empty(), "it may not be complete yet");
    window.press(Key::Escape);
    let secrets: Vec<String> = saved(&window);
    assert_eq!(secrets, ["sesame"]);
    let proxy = &window.app().settings.proxy;
    assert_eq!(proxy.address("x"), "http://me:x@proxy.example:3128");
    assert!(proxy.has_password);
    assert!(!window.read("config/settings.json").contains("sesame"));

    set_proxy(&mut window, "SOCKS5", &[("Password", "")]);
    window.press_with(CTRL, Key::A);
    window.press(Key::Delete);
    window.press(Key::Escape);
    let secrets: Vec<String> = saved(&window);
    assert!(secrets.is_empty(), "an empty password is none");
    assert!(!window.app().settings.proxy.has_password);
}

/// The name of the server is not known here, only on the other side of the proxy
/// server. `scripts/test-servers/hidden.sh` starts both.
#[test]
#[ignore = "needs servers"]
fn a_server_behind_a_proxy_server() {
    let host = server();
    let mut window = Window::new(&[]);
    let fields = [
        ("Address", &*host),
        ("Port", "1080"),
        (PROXY_USER, "tester"),
        ("Password", "proxy-secret"),
    ];
    set_proxy(&mut window, "SOCKS5", &fields);
    window.picture("proxy-plugins");
    window.press(Key::Escape);
    // The password comes from the keyring from now on.
    let mut window = window.restart();

    let title = "tester@hidden.example";
    let button = format!("Disconnect {title}");
    window.press_with(CTRL, Key::L);
    window.type_text(&format!("sftp://{title}:2242/"));
    window.press(Key::Enter);
    window.press(Key::Enter);
    assert!(window.has("Unknown server"), "{}", window.text());
    window.answer("Trust and connect");
    window.type_text("not-a-secret");
    window.press(Key::Enter);
    window.wait("the connection", |w| w.has(&button));
    window.click(&button);

    window.right_click_last(title);
    window.click("Edit…");
    window.click("More options");
    window.click_check_box("Connect without the proxy server");
    window.picture("without-proxy");
    window.answer("Connect");
    assert!(window.has("Connect to a server"), "{}", window.text());
    assert!(!window.has(&button));
}
