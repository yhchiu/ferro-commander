//! Tells which files of archives cannot be read.

use super::{
    dialogs::{Choice, buttons, describe, window},
    line, note, primary_button,
};
use crate::{
    format,
    i18n::{fill, t},
    theme::palette,
};
use egui::{Align, Context, FontId, Id, Rect, ScrollArea, Sense, Ui, WidgetInfo, WidgetType, vec2};
use ferro_core::{Location, jobs::Problem};

const HEIGHT: f32 = 42.0;

pub struct Problems {
    title: String,
    /// Paths, and what is wrong with these files.
    lines: Vec<(String, String)>,
}

impl Problems {
    /// `archives` are the ones that were checked.
    pub fn new(archives: &[Location], problems: &[Problem]) -> Self {
        let files: Vec<_> = archives.iter().filter_map(Location::file).collect();
        let name = |index: usize| {
            let name = files.get(index).and_then(|file| file.path.name());
            ferro_vfs::names::display(name.unwrap_or_default()).into_owned()
        };
        let lines = problems.iter().map(|problem| {
            let inside = problem.path.relative_to(&archives[problem.archive].path);
            let inside = ferro_vfs::names::display(inside.unwrap_or_default()).into_owned();
            let place = match (inside.is_empty(), archives.len()) {
                (true, _) => name(problem.archive),
                (false, 1) => inside,
                (false, _) => format!("{}/{inside}", name(problem.archive)),
            };
            let reason = format::error(&problem.error);
            (place, reason.replace('\n', " "))
        });
        let names: Vec<_> = (0..archives.len()).map(name).collect();
        Self {
            title: fill(t().damaged_title, &[&describe(&names)]),
            lines: lines.collect(),
        }
    }

    /// Draws the dialog. Returns whether it stays.
    pub fn show(&self, context: &Context, id: Id, is_new: bool) -> bool {
        let choice = window(context, id, 560.0, &self.title, |ui| {
            note(ui, fill(t().cannot_be_read, &[&self.lines.len()]));
            ScrollArea::vertical()
                .max_height(HEIGHT * 8.0)
                .auto_shrink([false, true])
                .show_rows(ui, HEIGHT, self.lines.len(), |ui, rows| {
                    for (place, reason) in &self.lines[rows] {
                        row(ui, place, reason);
                    }
                });
            buttons(ui, |ui| {
                let close = primary_button(ui, t().close, false);
                if is_new {
                    close.request_focus();
                }
                if ui.button(t().copy_list).clicked() {
                    let lines = self.lines.iter();
                    let lines = lines.map(|(place, reason)| format!("{place}\t{reason}\n"));
                    ui.ctx().copy_text(lines.collect());
                }
                close.clicked().then_some(Choice::Leave)
            })
        });
        choice.is_none()
    }
}

fn row(ui: &mut Ui, place: &str, reason: &str) {
    let size = vec2(ui.available_width(), HEIGHT - ui.spacing().item_spacing.y);
    let (area, response) = ui.allocate_exact_size(size, Sense::hover());
    response
        .widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, format!("{place}: {reason}")));
    let (first, second) = area.split_top_bottom_at_fraction(0.5);
    let p = palette(ui);
    let write = |ui: &Ui, area: Rect, text: &str, size, color| {
        line(
            ui,
            area,
            text,
            FontId::proportional(size),
            color,
            Align::Min,
        );
    };
    write(ui, first, place, 13.5, p.text);
    write(ui, second, reason, 12.0, p.danger);
    // What does not fit can still be read.
    response.on_hover_text(format!("{place}\n{reason}"));
}
