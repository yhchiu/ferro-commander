//! Drawing the rows of a text.

use crate::{
    theme::palette,
    ui::{line, text_width},
};
use egui::{
    Align, Color32, FontId, Label, Rect, ScrollArea, TextFormat, Ui, UiBuilder, text::LayoutJob,
    vec2,
};
use std::ops::Range;

pub const HEIGHT: f32 = 18.0;

fn font() -> FontId {
    FontId::monospace(13.0)
}

/// How rows fit into the window.
pub struct Frame {
    /// The space for the numbers of the lines.
    gutter: f32,
    wrap: bool,
    /// How many rows there are on the screen if none is broken.
    pub visible: usize,
    /// How many characters fit into a row before it is broken.
    pub columns: usize,
}

impl Frame {
    /// `digits` is the length of the largest number.
    pub fn new(ui: &Ui, digits: usize, wrap: bool) -> Self {
        let gutter = match digits {
            0 => 0.0,
            digits => 9.0 * digits as f32 + 14.0,
        };
        let room = ui.available_size() - vec2(gutter + 16.0, 0.0);
        let advance = text_width(ui, "0", font());
        Self {
            gutter,
            wrap,
            visible: (room.y / HEIGHT).floor().max(1.0) as usize,
            columns: match wrap {
                true => (room.x / advance).max(1.0) as usize,
                false => usize::MAX,
            },
        }
    }

    /// Which row is at the top when the end of a text is on the screen. The rows come from
    /// the last one of `count` to the first.
    pub fn last_top<'a>(&self, rows: impl Iterator<Item = &'a str>, count: usize) -> usize {
        let mut used = 0;
        for (index, row) in rows.enumerate() {
            // Characters outside ASCII can be twice as wide.
            let length = row.chars().map(|c| if c.is_ascii() { 1 } else { 2 });
            used += length.sum::<usize>().div_ceil(self.columns).max(1);
            if used > self.visible {
                return (count - index).min(count - 1);
            }
        }
        0
    }
}

/// Adds a part of a row, and marks what was found in the row.
pub fn add(
    job: &mut LayoutJob,
    row: &str,
    part: Range<usize>,
    found: Option<&Range<usize>>,
    color: Color32,
    mark: Color32,
) {
    let found = found.cloned().unwrap_or_default();
    let place = |at: usize| at.clamp(part.start, part.end);
    let (from, to) = (place(found.start), place(found.end));
    let parts = [
        (part.start..from, false),
        (from..to, true),
        (to..part.end, false),
    ];
    for (part, is_found) in parts {
        if part.is_empty() {
            continue;
        }
        let mut format = TextFormat::simple(font(), color);
        if is_found {
            format.background = mark;
        }
        job.append(&row[part].replace('\t', "    "), 0.0, format);
    }
}

pub struct Drawn {
    /// Stays the same when the text is scrolled, and with it what is selected.
    pub id: u64,
    pub job: LayoutJob,
    /// If a line begins here and its number is known.
    pub number: Option<u64>,
    /// Whether something was found in it.
    pub is_marked: bool,
}

/// Draws as many rows as there is space for. `widest` is how many characters they have if
/// they are not broken.
pub fn draw(
    ui: &mut Ui,
    area: Rect,
    frame: &Frame,
    widest: usize,
    rows: impl Iterator<Item = Drawn>,
) {
    let mut ui = ui.new_child(UiBuilder::new().max_rect(area));
    ui.set_clip_rect(area);
    if frame.wrap {
        return draw_all(&mut ui, area, frame, rows);
    }
    ScrollArea::horizontal()
        .auto_shrink(false)
        .show(&mut ui, |ui| {
            let width = widest as f32 * 8.0 + frame.gutter + 20.0;
            ui.set_width(width.max(area.width()));
            draw_all(ui, area, frame, rows);
        });
}

fn draw_all(ui: &mut Ui, area: Rect, frame: &Frame, rows: impl Iterator<Item = Drawn>) {
    let p = palette(ui);
    let mut top = area.top();
    for row in rows {
        if top > area.bottom() {
            break;
        }
        let left = area.left() + frame.gutter;
        let place = Rect::from_min_max(egui::pos2(left, top), area.right_bottom());
        let mut row_ui = ui.new_child(UiBuilder::new().max_rect(place).id_salt(row.id));
        let background = ui.painter().add(egui::Shape::Noop);
        let label = Label::new(row.job).selectable(true);
        let label = if frame.wrap {
            label.wrap()
        } else {
            label.extend()
        };
        let height = row_ui.add(label).rect.height().max(HEIGHT);
        let whole = Rect::from_x_y_ranges(area.x_range(), top..=top + height);
        if row.is_marked {
            let shape = egui::Shape::rect_filled(whole, 3.0, p.accent_fill());
            ui.painter().set(background, shape);
        }
        if let Some(number) = row.number {
            let place = Rect::from_min_size(whole.min, vec2(frame.gutter - 12.0, HEIGHT));
            let font = FontId::monospace(11.5);
            line(ui, place, &number.to_string(), font, p.faint, Align::Max);
        }
        top += height;
    }
}
