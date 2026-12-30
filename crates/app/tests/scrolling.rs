//! What is too long for its place: lists with their bars.

mod common;

use common::Window;
use egui::{Key, Rect, pos2, vec2};
use ferro_app::{keys::Command, settings::View, theme::BAR_SHORTEST};
use std::fs;

const VIEWS: [View; 3] = [View::Details, View::Brief, View::Thumbnails];

fn length(bar: Rect) -> f32 {
    bar.size().max_elem()
}

fn width(bar: Rect) -> f32 {
    bar.size().min_elem()
}

#[test]
fn every_view_has_a_bar_beside_its_items() {
    let names: Vec<_> = (0..300).map(|n| format!("file {n:03}.txt")).collect();
    let files: Vec<_> = names.iter().map(|name| (name.as_str(), "")).collect();
    let mut window = Window::new(&files);
    window.press(Key::ArrowDown);
    for size in [[1180.0, 760.0], [640.0, 400.0]] {
        window.resize(size);
        for view in VIEWS {
            window.app().panes[0].tab_mut().set_view(view);
            window.press(Key::Home);
            // The mouse is somewhere else.
            window.hover(pos2(5.0, size[1] - 5.0));
            window.settle();
            let bars = window.bars();
            assert_eq!(bars.len(), 1, "{view:?}: {bars:?}");
            let bar = bars[0];
            assert_eq!(width(bar), 6.0);
            assert!(length(bar) >= BAR_SHORTEST);
            // It is also there with the mouse on the list, and wider with the mouse on it.
            window.hover(bar.center() - vec2(40.0, 40.0));
            window.settle();
            assert_eq!(window.bars(), [bar]);
            window.hover(bar.center());
            window.settle();
            let wide = window.bars()[0];
            assert_eq!(width(wide), 10.0);
            window.picture(&format!("bar-{view:?}-{}", size[0]));
            // Nothing is below it.
            let is_file = |label: &String| label.starts_with("file ");
            for name in window.names(0).iter().filter(|name| is_file(name)) {
                for place in window.places_of(name) {
                    let is_seen = place.top() < wide.bottom() + 200.0;
                    let covered = place.shrink(0.1).intersects(wide);
                    assert!(!(is_seen && covered), "{view:?}: {name} {place} {wide}");
                }
            }
            // To the end and back.
            let (from, to) = (wide.center(), wide.center() + vec2(2000.0, 2000.0));
            window.drag_at(from, to);
            assert!(window.has("file 299.txt"), "{view:?}");
            window.press(Key::End);
            assert!(window.has("file 299.txt"));
        }
    }
}

#[test]
fn the_viewer_and_the_comparison_have_the_same_bars() {
    let text: String = (0..500).map(|n| format!("line {n}\n")).collect();
    let window = Window::new(&[("a.txt", &text)]);
    let other = text.replace("line 7", "row 7") + &"long ".repeat(200);
    fs::write(window.path("right").join("a.txt"), other).unwrap();
    let mut window = window.restart();
    window.select("a.txt");
    for (command, count) in [(Command::View, 1), (Command::CompareFiles, 2)] {
        window.app().run(command);
        window.settle();
        window.hover(pos2(5.0, 5.0));
        window.settle();
        let bars = window.bars();
        assert_eq!(bars.len(), count, "{command:?}: {bars:?}");
        assert!(bars.iter().all(|&bar| width(bar) == 6.0));
        window.hover(bars[0].center());
        window.settle();
        assert_eq!(width(window.bars()[0]), 10.0);
        window.press(Key::Escape);
    }
}
