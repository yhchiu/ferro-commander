//! The editor with a text of the largest size that it opens. This is the only test here, as
//! it looks at the memory of the whole program.

mod common;

use common::{CTRL, Window};
use egui::{Key, Modifiers};
use std::{
    fs,
    time::{Duration, Instant},
};

/// How much memory the program has needed at most since `forget`, in MiB.
#[cfg(target_os = "linux")]
mod memory {
    use std::fs;

    fn read(name: &str) -> u64 {
        let status = fs::read_to_string("/proc/self/status").unwrap();
        let line = status.lines().find(|line| line.starts_with(name));
        let size = line.unwrap().split_whitespace().nth(1).unwrap();
        size.parse::<u64>().unwrap() / 1024
    }

    pub fn forget() -> u64 {
        fs::write("/proc/self/clear_refs", "5").unwrap();
        read("VmRSS:")
    }

    pub fn most() -> u64 {
        read("VmHWM:")
    }
}

/// Draws some pictures and tells how long the longest and a usual one took.
fn pictures(window: &mut Window, count: usize) -> [Duration; 2] {
    let mut times: Vec<_> = (0..count)
        .map(|_| {
            let start = Instant::now();
            window.step();
            start.elapsed()
        })
        .collect();
    times.sort();
    [times[count - 1], times[count / 2]]
}

/// Repeats something until the text has almost the largest size.
fn large(part: impl Fn(usize) -> String) -> (String, usize) {
    let mut text = String::new();
    for count in 0.. {
        let next = part(count);
        if text.len() + next.len() + 10 > 8 << 20 {
            return (text, count);
        }
        text += &next;
    }
    unreachable!()
}

fn edit(name: &str, text: &str, count: usize) {
    /// Without optimisation everything takes longer.
    const LONGEST: Duration = Duration::from_millis(if cfg!(debug_assertions) { 1000 } else { 50 });
    let mut window = Window::new(&[]);
    fs::write(window.path("left/a.txt"), text).unwrap();
    window.press_with(CTRL, Key::R);
    window.select("a.txt");
    #[cfg(target_os = "linux")]
    let before = memory::forget();

    let start = Instant::now();
    window.press(Key::F4);
    let first = &text[..text.floor_char_boundary(20)];
    window.wait("the text", |window| window.text().contains(first));
    println!("{name}\nopen: {:?}", start.elapsed());
    let (_, shown) = window.long_field();
    assert!(
        shown.starts_with(first) && shown.len() < 50_000,
        "{}",
        shown.len()
    );

    let time = |window: &mut Window, what: &str, act: &mut dyn FnMut(&mut Window)| {
        act(window);
        let times = pictures(window, 5);
        println!("{what}: {times:?}");
        assert!(times[0] < LONGEST, "{what}: {times:?}");
    };
    time(&mut window, "nothing", &mut |_| ());
    let type_x = &mut |window: &mut Window| window.queue_text("x");
    time(&mut window, "type at the start", type_x);
    window.press_with(CTRL | Modifiers::CTRL, Key::End);
    time(&mut window, "type at the end", type_x);
    time(&mut window, "go up", &mut |window| {
        window.queue(Key::ArrowUp)
    });
    time(&mut window, "scroll", &mut |window| {
        window.queue(Key::PageUp)
    });
    window.press_with(CTRL, Key::S);
    let changed = format!("x{text}x");
    assert!(window.read("left/a.txt") == changed, "not what was typed");

    // The words in all lines.
    let start = Instant::now();
    window.press_with(CTRL, Key::H);
    window.type_text("some words");
    window.click_field("By");
    window.type_text("other");
    window.click("Replace all");
    println!("replace all: {:?}", start.elapsed());
    let replaced = format!("{count} replaced");
    assert!(window.has(&replaced), "{}", window.text());
    window.press(Key::Escape);
    window.press_with(CTRL, Key::S);
    let expected = changed.replace("some words", "other");
    assert!(
        window.read("left/a.txt") == expected,
        "not everything was replaced"
    );
    window.press_with(CTRL, Key::Z);
    window.press_with(CTRL, Key::S);
    assert!(window.read("left/a.txt") == changed, "not undone");
    drop((changed, expected));

    // The rows end elsewhere.
    let start = Instant::now();
    window.resize([600.0, 500.0]);
    window.settle();
    println!("resize: {:?}", start.elapsed());
    window.press_with(CTRL, Key::A);
    window.event(egui::Event::Cut);
    window.settle();
    assert!(
        window.clipboard.len() == text.len() + 2,
        "not everything was cut"
    );
    window.type_text("new");
    window.press_with(CTRL, Key::S);
    assert_eq!(window.read("left/a.txt"), "new");

    #[cfg(target_os = "linux")]
    {
        let most = memory::most();
        println!("memory: {before} -> {most} MiB");
        assert!(most - before < 200, "{name} needs {} MiB", most - before);
    }
}

#[test]
fn a_text_of_eight_megabytes_is_edited() {
    let (text, count) = large(|line| format!("{line:07} some words, and 字, in every line\n"));
    edit("short lines", &text, count);
    let long = "這是一段很長的文字，沒有換行。".repeat(20);
    let (text, count) = large(|line| format!("{line:07} some words {long}\n"));
    edit("long lines", &text, count);
    let (text, count) = large(|word| format!("{word:07} some words, and more, "));
    edit("a single line", &text, count);
}
