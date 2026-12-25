//! Installing, turning off and removing plugins in the settings. The example plugin
//! serves as a new one, and with changes to its file as many unusable ones.

mod common;

use common::{CTRL, Window};
use egui::Key;
use ferro_plugin::{
    abi::{ABI_VERSION, PluginTable},
    host,
};
use std::{env::consts::DLL_SUFFIX, fs};

/// The file of the example plugin.
fn memory() -> Vec<u8> {
    let program = std::env::current_exe().unwrap();
    fs::read(program.parent().unwrap().join(host::file_name("memory"))).unwrap()
}

/// Makes a file for the left pane. Its name is that of a library.
fn put(window: &mut Window, name: &str, data: &[u8]) -> String {
    let name = format!("{name}{DLL_SUFFIX}");
    fs::write(window.path("left").join(&name), data).unwrap();
    window.press(Key::F2);
    window.press(Key::Escape);
    window.press_with(CTRL, Key::R);
    window.select(&name);
    name
}

fn open_page(window: &mut Window) {
    window.press_with(CTRL, Key::Comma);
    window.click("Plugins");
}

const REMOVE: &str = "Remove plugin Memory";

#[test]
fn plugins_come_and_go_while_the_program_runs() {
    let mut window = Window::new(&[]);
    open_page(&mut window);
    assert!(window.has("Memory") && !window.has(REMOVE));
    window.press(Key::Escape);

    // The one that the user installs counts instead of the one that was there.
    put(&mut window, "download", &memory());
    open_page(&mut window);
    window.answer("Install");
    let version = env!("CARGO_PKG_VERSION");
    let notice = format!("Installed: Memory {version}");
    assert!(window.has(&notice), "{}", window.text());
    assert!(window.has(REMOVE));
    window.picture("plugin-installed");
    let own = window
        .path("config/plugins")
        .join(host::file_name("memory"));
    assert!(own.exists());

    // Those that are turned off are not even loaded.
    window.click_check_box("Memory");
    window.press(Key::Escape);
    window.press_with(CTRL, Key::N);
    assert!(window.has("FTP") && !window.has("Memory"));
    window.press(Key::Escape);
    let mut window = window.restart();
    window.press_with(CTRL, Key::N);
    assert!(window.has("FTP") && !window.has("Memory"));
    window.press(Key::Escape);
    open_page(&mut window);
    window.picture("plugin-off");
    window.click_check_box("Memory");
    assert!(window.app().settings.plugins_off.is_empty());

    window.click(REMOVE);
    assert!(window.has("Remove the plugin “Memory”?"));
    window.answer("Cancel");
    assert!(own.exists());
    window.click(REMOVE);
    window.answer("Remove");
    assert!(!own.exists());
    assert!(window.has("Memory") && !window.has(REMOVE));
    window.press(Key::Escape);
    window.press_with(CTRL, Key::N);
    window.click("Memory");
    window.type_text("used-again");
    window.press(Key::Enter);
    assert!(window.has("Disconnect Memory"), "{}", window.text());
}

/// A header that only says for which system it is.
fn foreign() -> (Vec<u8>, &'static str) {
    let mut data = vec![0; 200];
    if cfg!(windows) {
        data[..6].copy_from_slice(b"\x7fELF\x02\x01");
        (data[16], data[18]) = (3, 62);
        (data, "Linux")
    } else {
        data[..2].copy_from_slice(b"MZ");
        data[0x3c] = 100;
        data[100..102].copy_from_slice(b"PE");
        data[123] = 0x20;
        (data, "Windows")
    }
}

#[test]
fn unusable_plugins_are_refused_with_a_reason() {
    let whole = memory();
    let half = whole[..whole.len() / 2].to_vec();
    // The first two members of the table with its functions are its size and the
    // version of the interface.
    let table = [size_of::<PluginTable>() as u32, ABI_VERSION];
    let table = table.map(u32::to_le_bytes).concat();
    let with_version = |version: u8| {
        let mut data = whole.clone();
        let places = whole.chunks_exact(8).enumerate();
        for (place, _) in places.filter(|(_, chunk)| *chunk == table) {
            data[place * 8 + 4] = version;
        }
        data
    };
    let (foreign, system) = foreign();
    let versions = |theirs| {
        format!(
            "version {theirs} of the plugin interface, and this program has version {ABI_VERSION}."
        )
    };
    let cases = [
        ("half", half, "Its end is missing.".to_owned()),
        (
            "newer",
            with_version(9),
            format!(
                "needs a newer version of Ferro Commander: it uses {}",
                versions(9)
            ),
        ),
        (
            "older",
            with_version(0),
            format!(
                "too old for this version of Ferro Commander: it uses {}",
                versions(0)
            ),
        ),
        (
            "foreign",
            foreign,
            format!("made for {system}, not for this computer."),
        ),
        ("text", b"text".to_vec(), "This is not a library".to_owned()),
    ];
    let mut window = Window::new(&[]);
    for (name, data, reason) in cases {
        let file = put(&mut window, name, &data);
        open_page(&mut window);
        window.answer("Install");
        let text = window.text();
        assert!(text.contains(&format!("{file}: ")), "{text}");
        assert!(text.contains(&reason), "{reason}\n{text}");
        window.picture(&format!("plugin-{name}"));
        assert!(window.has("Memory") && !window.has(REMOVE));
        window.press(Key::Escape);
    }
    let own = window.path("config/plugins");
    assert!(host::plugin_files(&own).is_empty());

    // Files that got there in another way are shown as well, and can be removed.
    let broken = own.join(host::file_name("broken"));
    fs::write(&broken, &whole[..whole.len() / 2]).unwrap();
    let mut window = window.restart();
    open_page(&mut window);
    assert!(
        window.text().contains("Its end is missing."),
        "{}",
        window.text()
    );
    window.picture("plugin-broken");
    // Long lists of file types do not make the page wider than its window.
    let right = |label: &str| window.place_of(label).right();
    assert!(right("Install") <= right("Close"));
    window.click(&format!("Remove plugin {}", host::file_name("broken")));
    window.answer("Remove");
    assert!(!broken.exists());
    assert!(
        !window.text().contains("Its end is missing."),
        "{}",
        window.text()
    );
}
