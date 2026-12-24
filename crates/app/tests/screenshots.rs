//! Makes the pictures in `docs/images`. Run with
//! `cargo test --workspace --test screenshots -- --ignored --test-threads 1`.

mod common;

use common::{ALT, CTRL, CTRL_SHIFT, SHIFT, Window};
use egui::Key;
use ferro_app::{
    i18n::Language,
    settings::{Settings, Storage, Theme},
};
use std::{
    fs,
    path::Path,
    time::{Duration, Instant, SystemTime},
};

const SIZE: [f32; 2] = [1180.0, 720.0];

const ENGLISH: [&[&str]; 2] = [
    &[
        "Drafts/",
        "Photos/",
        "Website/",
        "Budget 2026.xlsx",
        "Interview.mp3",
        "Meeting notes.docx",
        "Presentation.pdf",
        "archive.tar.gz",
        "chapter 2.txt",
        "chapter 10.txt",
        "icon.png",
        "main.rs",
        "readme.md",
    ],
    &[
        "Backups/",
        "Music/",
        "Holiday 01.jpg",
        "Holiday 02.jpg",
        "Holiday 03.jpg",
        "video.mp4",
    ],
];

const CHINESE: [&[&str]; 2] = [
    &[
        "照片/",
        "網站/",
        "草稿/",
        "預算表 2026.xlsx",
        "訪談錄音.mp3",
        "會議紀錄.docx",
        "簡報.pdf",
        "archive.tar.gz",
        "第 2 章.txt",
        "第 10 章.txt",
        "icon.png",
        "main.rs",
        "readme.md",
    ],
    &[
        "備份/",
        "音樂/",
        "旅行 01.jpg",
        "旅行 02.jpg",
        "旅行 03.jpg",
        "影片.mp4",
    ],
];

const BEFORE: &str = r#"//! Counts the words of a text.

use std::{collections::HashMap, fs};

fn count(text: &str) -> HashMap<&str, usize> {
    let mut words = HashMap::new();
    for word in text.split(' ') {
        *words.entry(word).or_insert(0) += 1;
    }
    words
}

fn main() {
    let text = fs::read_to_string("readme.md").unwrap();
    let mut words: Vec<_> = count(&text).into_iter().collect();
    words.sort();
    for (word, number) in words {
        println!("{number} {word}");
    }
}
"#;

const AFTER: &str = r#"//! Counts the words of a text.

use std::{collections::HashMap, env, fs};

/// How often each word is there.
fn count(text: &str) -> HashMap<&str, usize> {
    let mut words = HashMap::new();
    for word in text.split_whitespace() {
        *words.entry(word).or_insert(0) += 1;
    }
    words
}

fn main() {
    let name = env::args().nth(1).expect("the name of a file");
    let text = fs::read_to_string(name).unwrap();
    let mut words: Vec<_> = count(&text).into_iter().collect();
    // The most frequent ones first.
    words.sort_by_key(|(_, number)| std::cmp::Reverse(*number));
    for (word, number) in words {
        println!("{number} {word}");
    }
}
"#;

/// A window with a few files, drives and saved servers.
fn open(language: Language, theme: Theme) -> Window {
    let is_chinese = language == Language::TraditionalChinese;
    let (sides, files) = if is_chinese {
        (["專案", "隨身碟"], CHINESE)
    } else {
        (["Projects", "Stick"], ENGLISH)
    };
    let mut builder = tempfile::Builder::new();
    let folder = builder.prefix("demo").rand_bytes(0).tempdir().unwrap();
    for (side, names) in sides.iter().zip(files) {
        for (index, name) in names.iter().enumerate() {
            let path = folder.path().join(side).join(name);
            if name.ends_with('/') {
                fs::create_dir_all(path).unwrap();
            } else {
                let size = 1500 * (index + 1) * (index + 1) * 17;
                fs::write(path, vec![b'x'; size]).unwrap();
            }
        }
    }
    let storage = Storage::new(folder.path().join("config"));
    let settings = Settings {
        language,
        theme,
        ..Default::default()
    };
    storage.save("settings.json", &settings).unwrap();
    let site = |id: u64, name: &str, plugin: &str| {
        serde_json::json!({ "id": id, "name": name, "plugin": plugin, "values": {},
            "has_secret": false })
    };
    let sites = [site(1, "NAS", "smb"), site(2, "files.example", "ftp")];
    storage.save("sites.json", &sites).unwrap();

    let root = folder.path().to_owned();
    let mut window = Window::open_for_pictures(folder, sides, SIZE);
    let stick = if is_chinese { "隨身碟" } else { "STICK" };
    let disk = if is_chinese {
        "備份硬碟"
    } else {
        "Backup disk"
    };
    window.drives.add(stick, &root.join(sides[1]), true);
    window.drives.add(disk, Path::new(""), false);
    window.app().drives.refresh();
    window.wait("the drives", |w| w.has(stick) && w.has(disk));
    window
}

fn save(window: &mut Window, name: &str) {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/images");
    window.save_picture(&folder.join(format!("{name}.png")));
}

#[test]
#[ignore = "writes to the repository"]
fn english() {
    let mut window = open(Language::English, Theme::Dark);
    window.select("Meeting notes.docx");
    for _ in 0..3 {
        window.press(Key::Insert);
    }
    save(&mut window, "main-en");
    window.press_with(CTRL, Key::M);
    window.press_with(CTRL, Key::A);
    window.type_text("[Y]-[M] [N] [C]");
    save(&mut window, "rename-en");
    window.press(Key::Escape);
    window.select("Meeting notes.docx");
    for _ in 0..3 {
        window.press(Key::Insert);
    }
    fs::write(window.path("Projects/main.rs"), AFTER).unwrap();
    fs::write(window.path("Stick/main.rs"), BEFORE).unwrap();
    window.press_with(CTRL, Key::R);
    window.select("main.rs");
    window.press_with(SHIFT, Key::F3);
    // The colours come a moment later.
    window.wait("the texts", |w| w.has("5 differences"));
    let start = Instant::now();
    window.wait("colours", |_| start.elapsed() > Duration::from_secs(2));
    save(&mut window, "compare-en");
}

#[test]
#[ignore = "writes to the repository"]
fn chinese() {
    let mut window = open(Language::TraditionalChinese, Theme::Light);
    window.select("會議紀錄.docx");
    for _ in 0..3 {
        window.press(Key::Insert);
    }
    save(&mut window, "main-zh-TW");
    window.press_with(CTRL, Key::N);
    save(&mut window, "connect-zh-TW");
    window.press(Key::Escape);
    window.press_with(ALT, Key::F7);
    window.type_text("*.txt; *.md");
    window.press(Key::Enter);
    save(&mut window, "search-zh-TW");
    window.press(Key::Escape);
    window.press(Key::Escape);
    let folders = [window.path("專案"), window.path("隨身碟")];
    let hour = Duration::from_secs(3600);
    // Three files that differ, and one that is the same.
    for (name, texts, ages) in [
        ("readme.md", ["Ferro Commander", "Ferro"], [1, 30]),
        ("第 2 章.txt", ["春天", "春天來了，花都開了"], [50, 2]),
        ("網站/index.html", ["<html lang=zh>", "<html>"], [3, 90]),
        ("簡報.pdf", ["PDF", "PDF"], [70, 70]),
    ] {
        for ((folder, text), age) in folders.iter().zip(texts).zip(ages) {
            let path = folder.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            let file = fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(SystemTime::now() - hour * age).unwrap();
        }
    }
    window.press_with(CTRL, Key::R);
    window.press_with(CTRL_SHIFT, Key::S);
    save(&mut window, "sync-zh-TW");
}
