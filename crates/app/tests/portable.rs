//! Settings next to the program. `scripts/test-deb.sh` also starts such a program from
//! a disk that is only for reading.

mod common;

use common::{CTRL, Window};
use egui::Key;
use ferro_plugin::host;
use std::{
    env::consts::EXE_SUFFIX,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// What the program at this path says about its plugins.
fn plugins(program: &Path) -> String {
    let output = Command::new(program)
        .arg("--plugins")
        .env_remove("FERRO_PLUGINS")
        .output()
        .unwrap();
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn a_portable_program_takes_everything_from_its_folder() {
    let folder = tempfile::tempdir().unwrap();
    let program = folder.path().join(format!("ferrocmd{EXE_SUFFIX}"));
    let built = PathBuf::from(env!("CARGO_BIN_EXE_ferrocmd"));
    fs::copy(&built, &program).unwrap();
    // The example plugin, as if the user had installed it in the settings.
    let plugin = host::file_name("memory");
    let own = folder.path().join("settings").join("plugins");
    fs::create_dir_all(&own).unwrap();
    let test = std::env::current_exe().unwrap();
    fs::copy(test.with_file_name(&plugin), own.join(&plugin)).unwrap();
    assert!(!plugins(&program).contains("memory"));

    fs::write(folder.path().join("portable.txt"), "").unwrap();
    let found = plugins(&program);
    assert!(found.contains("memory: "), "{found}");
}

#[test]
fn settings_that_cannot_be_kept_are_told_once() {
    let mut window = Window::new(&[("folder/a.txt", "a")]);
    let config = window.path("config");
    window.press_with(CTRL, Key::Comma);
    let place = format!("The settings are kept in {}", config.display());
    assert!(window.has(&place), "{}", window.text());
    window.press(Key::Escape);

    // No user can write into a file as if it were a folder, not even root.
    fs::remove_dir_all(&config).unwrap();
    fs::write(&config, "").unwrap();
    let problem = format!("The settings cannot be kept in {}", config.display());
    window.double_click("folder");
    assert!(!window.has(&problem));
    window.press_with(CTRL, Key::H);
    assert!(window.has(&problem), "{}", window.text());
    window.picture("not-kept");
    window.press_with(CTRL, Key::H);
    let text = window.text();
    assert_eq!(text.matches(&problem).count(), 1, "{text}");
    assert_eq!(window.names(0), ["a.txt"]);
}
