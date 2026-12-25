//! Tabs of the last time, which wait until somebody goes there.

mod common;

use common::*;
use egui::{Key, vec2};
use ferro_app::{
    settings::{SavedTab, Settings},
    visits::Visit,
};
use std::fs;
use zip::{AesMode, write::SimpleFileOptions};

/// Ends the program and starts it with tabs for folders of the test at the left.
fn open(window: Window, folders: &[&str], active: usize) -> Window {
    let mut window = window;
    window.app().end();
    let place = |folder: &&str| SavedTab {
        place: Visit {
            path: ferro_vfs::LocalFs::from_native(&window.path("").join(folder)),
            ..Visit::default()
        },
        ..SavedTab::default()
    };
    let mut settings: Settings =
        serde_json::from_str(&window.read("config/settings.json")).unwrap();
    settings.window.panes[0].list = folders.iter().map(place).collect();
    settings.window.panes[0].active = active;
    let text = serde_json::to_string(&settings).unwrap();
    fs::write(window.path("config/settings.json"), text).unwrap();
    window.restart_as_it_was()
}

/// The names of the tabs at the left. Those that were read have a star, and the one that is
/// shown has brackets.
fn tabs(window: &mut Window) -> String {
    let pane = &window.app().panes[0];
    let title = |(index, tab): (usize, &ferro_app::tab::Tab)| {
        let star = if tab.is_loaded { "*" } else { "" };
        let title = ferro_app::ui::pane::title(tab) + star;
        match index == pane.active {
            true => format!("[{title}]"),
            false => title,
        }
    };
    let titles: Vec<_> = pane.tabs.iter().enumerate().map(title).collect();
    titles.join(" ")
}

#[test]
fn only_the_tabs_that_are_shown_are_read() {
    let names: Vec<_> = (0..40).map(|index| format!("left/{index}")).collect();
    let files: Vec<_> = (0..40).map(|index| format!("{index}/x")).collect();
    let files: Vec<_> = files.iter().map(|name| (name.as_str(), "")).collect();
    let folders: Vec<_> = names.iter().map(String::as_str).collect();
    let mut window = open(Window::new(&files), &folders, 7);
    let read = |window: &mut Window| -> Vec<usize> {
        let tabs = window.app().panes[0].tabs.iter().enumerate();
        let read = tabs.filter(|(_, tab)| tab.is_loaded || tab.is_loading());
        read.map(|(index, _)| index).collect()
    };
    assert_eq!(read(&mut window), [7]);
    assert_eq!(window.names(0), ["x"]);
    window.press_with(CTRL, Key::Tab);
    assert_eq!(read(&mut window), [7, 8]);
    assert_eq!(window.names(0), ["x"]);
    window.click("10");
    assert_eq!(read(&mut window), [7, 8, 10]);

    // Nothing else is a reason: hidden files, files that change, or another order.
    window.press_with(CTRL, Key::H);
    window.press_with(CTRL, Key::R);
    window.press(Key::F7);
    window.type_text("new");
    window.press(Key::Enter);
    window.wait("the folder", |window| window.names(0) == ["new", "x"]);
    window.app().run(ferro_app::keys::Command::UsualOrder);
    window.settle();
    assert_eq!(read(&mut window), [7, 8, 10]);

    // They come back though nobody looked at them.
    window = window.restart_as_it_was();
    assert_eq!(window.app().panes[0].tabs.len(), 40);
    assert_eq!(read(&mut window), [10]);
    // The history only knows where the user was.
    assert_eq!(
        window.read("config/history.json").matches("/left/").count(),
        3
    );
}

#[test]
fn a_tab_waits_for_its_folder() {
    let files = [("a/x", ""), ("b/y", "")];
    let mut window = open(Window::new(&files), &["left/gone/deep", "left/a"], 0);
    assert_eq!(tabs(&mut window), "[deep] a");
    let folder = format!("gone{}deep", std::path::MAIN_SEPARATOR);
    assert!(window.text().contains(&folder), "{}", window.text());
    assert!(window.has("Try again") && window.names(0).is_empty());
    window.picture("tab-waits");
    // It still is not there.
    window.press(Key::Enter);
    window.press_with(CTRL, Key::R);
    window.click("Try again");
    assert_eq!(tabs(&mut window), "[deep] a");
    fs::create_dir_all(window.path("left/gone/deep")).unwrap();
    fs::write(window.path("left/gone/deep/z"), "").unwrap();
    window.press(Key::Enter);
    assert_eq!(tabs(&mut window), "[deep*] a");
    assert_eq!(window.names(0), ["z"]);

    // From now on it is like others, which go to the next folder that is there. Windows
    // cannot delete a folder while the program looks after it.
    window.press_with(CTRL, Key::Tab);
    fs::remove_dir_all(window.path("left/gone")).unwrap();
    window.press_with(CTRL, Key::Tab);
    assert_eq!(tabs(&mut window), "[left*] a*");
}

#[test]
fn a_tab_that_waits_can_go_elsewhere() {
    let files = [("a/x", ""), ("b/y", "")];
    let mut window = open(Window::new(&files), &["left/gone", "left/a"], 0);
    window.press(Key::Backspace);
    assert_eq!(tabs(&mut window), "[left*] a");
    // The place above it may be missing, too.
    window = open(window, &["left/gone/deep", "left/a"], 0);
    window.press(Key::Backspace);
    assert_eq!(tabs(&mut window), "[deep] a");
    assert!(window.has("Try again"));
    // It is tried again whenever the user comes back.
    window.press_with(CTRL, Key::Tab);
    fs::create_dir_all(window.path("left/gone/deep")).unwrap();
    window.click("deep");
    assert_eq!(tabs(&mut window), "[deep*] a*");
}

#[test]
fn tabs_that_wait_are_tabs_like_others() {
    let files = [("a/x", ""), ("b/y", ""), ("c/z", "")];
    let folders = ["left/a", "left/b", "left/gone", "left/c"];
    let mut window = open(Window::new(&files), &folders, 0);
    assert_eq!(tabs(&mut window), "[a*] b gone c");
    window.right_click_last("b");
    window.click_menu("Lock tab");
    window.right_click_last("c");
    window.click_menu("Rename tab");
    window.press_with(CTRL, Key::A);
    window.type_text("third");
    window.press(Key::Enter);
    assert_eq!(tabs(&mut window), "[a*] b gone third");
    // The middle button closes one.
    window.app().panes[0].close(2);
    window.settle();
    assert_eq!(tabs(&mut window), "[a*] b third");
    let (from, to) = (window.place_of("third"), window.places_of("a")[0]);
    window.drag_at(from.center(), to.left_center() + vec2(4.0, 0.0));
    // Whoever moves it sees it.
    assert_eq!(tabs(&mut window), "[third*] a* b");
    window = window.restart_as_it_was();
    assert_eq!(tabs(&mut window), "[third*] a b");
    assert!(window.app().panes[0].tabs[2].is_locked);

    // Closing a tab shows the next one.
    window.press_with(CTRL, Key::W);
    assert_eq!(tabs(&mut window), "[a*] b");
}

#[test]
fn folders_on_the_command_line_open_in_front() {
    let files = [("a/x", ""), ("b/y", ""), ("c/z", "")];
    let window = open(Window::new(&files), &["left/a", "left/b"], 0);
    let mut window = window.restart_with(["left/c", "right"]);
    assert_eq!(tabs(&mut window), "a [c*] b");
    assert_eq!(window.app().panes[1].tabs.len(), 1, "it is there already");
    let mut window = window.restart_with(["left/b", "right"]);
    assert_eq!(tabs(&mut window), "a c [b*]");
    // They are like all others the next time.
    let mut window = window.restart_as_it_was();
    assert_eq!(tabs(&mut window), "a c [b*]");
    // A new one goes to a folder that is there.
    window = window.restart_with(["left/no/such/folder", "right"]);
    assert_eq!(tabs(&mut window), "a c b [left*]");
}

/// Opens the form for a server of the example plugin.
fn open_form(window: &mut Window, name: &str) {
    window.press_with(CTRL, Key::N);
    if window.has("Memory") {
        window.click("Memory");
    }
    window.type_text(name);
}

fn new_folder(window: &mut Window, name: &str) {
    window.press(Key::F7);
    window.type_text(name);
    window.press(Key::Enter);
}

/// Connects to a new server, and shows two of its folders and one of this computer.
fn two_tabs_on_a_server(window: &mut Window, name: &str) {
    let here = window.path("left").display().to_string();
    open_form(window, name);
    window.press(Key::Enter);
    assert!(window.has("Disconnect Memory"), "{}", window.text());
    for folder in ["one", "two"] {
        new_folder(window, folder);
        window.double_click(folder);
        new_folder(window, &format!("in {folder}"));
        if folder == "one" {
            window.press_with(CTRL, Key::T);
            window.press(Key::Backspace);
        }
    }
    window.press_with(CTRL, Key::T);
    window.press_with(CTRL, Key::L);
    window.type_text(&format!("file://{here}"));
    window.press(Key::Enter);
    assert_eq!(tabs(window), "one* two* [left*]");
}

#[test]
fn servers_wait_until_the_user_connects() {
    let mut window = Window::new(&[("a.txt", "")]);
    two_tabs_on_a_server(&mut window, "back-again");
    window.click("one");
    let mut window = window.restart_as_it_was();
    let settings = window.read("config/settings.json");
    assert!(settings.contains("mem://back-again"), "{settings}");
    assert_eq!(tabs(&mut window), "[one] two left");
    assert!(window.has("Not connected") && !window.has("Disconnect Memory"));
    window.picture("tab-not-connected");
    // It is a tab like others, and nothing here changes that.
    window.press_with(CTRL, Key::T);
    window.press_with(CTRL, Key::H);
    assert_eq!(tabs(&mut window), "one [one] two left");
    window.press_with(CTRL, Key::W);
    window.press(Key::Backspace);
    window.press(Key::F5);
    assert!(window.has("Not connected"), "{}", window.text());
    window.press_with(CTRL, Key::PageUp);
    window.click("left");
    assert_eq!(window.names(0), ["a.txt"]);

    // Nothing is saved about the server anymore, so the form comes with what is known.
    window.right_click_last("Memory");
    window.click("Remove");
    window.answer("Remove");
    window.click("one");
    window.answer("Connect");
    assert!(window.has("Connect to a server"), "{}", window.text());
    window.press(Key::Escape);
    assert!(window.has("Not connected"));
    window.press(Key::Enter);
    window.type_text("back-again");
    window.press(Key::Enter);
    assert!(window.has("Disconnect Memory"), "{}", window.text());
    assert_eq!(tabs(&mut window), "[one*] two left*");
    assert_eq!(window.names(0), ["in one"]);
    window.click("two");
    assert_eq!(window.names(0), ["in two"]);
    assert_eq!(tabs(&mut window), "one* [two*] left*");
}

#[test]
fn saved_servers_are_used_again() {
    let mut window = Window::new(&[]);
    open_form(&mut window, "waiting-kept");
    window.press(Key::Tab);
    window.type_text("geheim");
    window.click_field("Name (optional)");
    window.type_text("My server");
    window.click("Keep the password in the keyring of the system");
    window.press(Key::Enter);
    window.wait("the connection", |w| w.has("Disconnect My server"));
    new_folder(&mut window, "sub");
    window.double_click("sub");
    new_folder(&mut window, "found");
    // The tab stays where it is, even if it is locked.
    let tab = window.places_of("sub")[0].center();
    window.right_click_at(tab);
    window.click_menu("Lock tab");
    let mut window = window.restart_as_it_was();
    let settings = window.read("config/settings.json");
    assert!(!settings.contains("geheim"));
    assert_eq!(tabs(&mut window), "[sub]");
    let site = *window.secrets.0.lock().unwrap().keys().next().unwrap();
    let secret = |password: &str| format!(r#"{{"password":"{password}"}}"#);
    window
        .secrets
        .0
        .lock()
        .unwrap()
        .insert(site, secret("wrong"));
    window.press_with(CTRL, Key::R);
    assert!(window.has("User name or password is wrong."));
    window.press(Key::Escape);
    assert!(window.has("Not connected"));

    window
        .secrets
        .0
        .lock()
        .unwrap()
        .insert(site, secret("geheim"));
    window.answer("Connect");
    window.wait("the connection", |w| w.has("Disconnect My server"));
    assert_eq!(window.names(0), ["found"]);
    assert_eq!(tabs(&mut window), "[sub*]");
}

#[test]
fn disconnecting_lets_tabs_wait_again() {
    let mut window = Window::new(&[]);
    two_tabs_on_a_server(&mut window, "waits-twice");
    let mut window = window.restart_as_it_was();
    window.click("two");
    window.answer("Connect");
    assert_eq!(tabs(&mut window), "one [two*] left*");
    window.click("Disconnect Memory");
    // Nobody has seen the first one so far. The other one goes home as always.
    window.click("one");
    assert!(window.has("Not connected"), "{}", window.text());
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["in one"], "{}", window.text());
}

/// Packs the file `a.txt` at the left into `a.7z` at the right.
fn pack(window: &mut Window, hides_names: bool) {
    window.select("a.txt");
    window.press_with(ALT, Key::F5);
    window.click_combo("Type");
    window.click_last("7z");
    if hides_names {
        for label in [
            "Password (if the files shall be encrypted)",
            "Repeat the password",
        ] {
            window.click_field(label);
            window.type_text("geheim");
        }
        window.click("Encrypt the names of the files as well");
    }
    window.answer("Pack");
}

#[test]
fn archives_are_opened_again() {
    let mut window = Window::new(&[("a.txt", "text")]);
    let inner = zip(&[("deep/b.txt", b"b")]);
    let outer = zip(&[("docs/inner.zip", &inner), ("docs/c.txt", b"c")]);
    fs::write(window.path("left/outer.zip"), outer).unwrap();
    window.press_with(CTRL, Key::R);
    window.double_click("outer.zip");
    window.double_click("docs");
    window.press_with(CTRL, Key::T);
    window.double_click("inner.zip");
    window.double_click("deep");
    assert_eq!(tabs(&mut window), "docs* [deep*]");
    let mut window = window.restart_as_it_was();
    window.wait("the archive", |window| window.names(0) == ["b.txt"]);
    assert_eq!(tabs(&mut window), "docs [deep*]");
    let tab = window.places_of("docs")[0].center();
    window.click_at(tab);
    assert_eq!(window.names(0), ["c.txt", "inner.zip"]);
    // They lead out of the archive as before.
    window.press(Key::Backspace);
    window.press(Key::Backspace);
    assert_eq!(window.names(0), ["a.txt", "outer.zip"]);
}

#[test]
fn the_program_does_not_start_with_a_question() {
    let mut window = Window::new(&[("a.txt", "text")]);
    pack(&mut window, true);
    window.press(Key::Tab);
    window.double_click("a.7z");
    assert_eq!(window.names(1), ["a.txt"], "{}", window.text());
    let mut window = window.restart_as_it_was();
    window.wait("the archive", |w| {
        w.has("This archive asks for a password.")
    });
    assert!(!window.has("Encrypted archive"), "{}", window.text());
    window.picture("tab-asks");
    window.answer("Open");
    window.wait("a question", |w| w.has("Encrypted archive"));
    window.press(Key::Escape);
    window.wait("the tab", |w| w.has("This archive asks for a password."));
    window.press(Key::Enter);
    window.wait("a question", |w| w.has("Encrypted archive"));
    window.type_text("geheim");
    window.press(Key::Enter);
    window.wait("the archive", |window| window.names(1) == ["a.txt"]);
}

#[test]
fn names_that_everybody_can_see_need_no_password() {
    let options = SimpleFileOptions::default().with_aes_encryption(AesMode::Aes256, "geheim");
    let mut window = Window::new(&[]);
    fs::write(
        window.path("left/secret.zip"),
        zip_with(&[("a.txt", b"text")], options),
    )
    .unwrap();
    window.press_with(CTRL, Key::R);
    window.double_click("secret.zip");
    window.press(Key::Enter);
    assert_eq!(window.names(0), ["a.txt"]);
    let mut window = window.restart_as_it_was();
    window.wait("the archive", |window| window.names(0) == ["a.txt"]);
    assert!(!window.has("Encrypted archive"));
    // Whoever wants more has to know it.
    window.select("a.txt");
    window.press(Key::F3);
    window.wait("a question", |w| w.has("Encrypted archive"));
    window.press(Key::Escape);
}

#[test]
fn archives_on_servers_wait_for_the_server() {
    let mut window = Window::new(&[]);
    let archive = zip(&[("docs/b.txt", b"b")]);
    fs::write(window.path("left/a.zip"), archive).unwrap();
    window.press_with(CTRL, Key::R);
    window.press(Key::Tab);
    open_form(&mut window, "with-archive");
    window.press(Key::Enter);
    window.press(Key::Tab);
    window.select("a.zip");
    window.press(Key::F5);
    window.press(Key::Enter);
    window.press(Key::Tab);
    let place = window.places_of("a.zip")[1].center();
    window.double_click_at(place);
    window.double_click("docs");
    assert_eq!(window.names(1), ["b.txt"], "{}", window.text());
    let mut window = window.restart_as_it_was();
    assert!(window.has("Not connected"));
    window.press(Key::Enter);
    window.wait("the archive", |window| window.names(1) == ["b.txt"]);
    window.press(Key::Backspace);
    window.press(Key::Backspace);
    assert_eq!(window.names(1), ["a.zip"]);
}
