//! Tells about many files, such as which ones cannot be read.

use super::{
    dialogs::{Choice, buttons, describe, window},
    icon_button_at, line, note, primary_button,
};
use crate::{
    format,
    i18n::{fill, t},
    theme::palette,
};
use egui::{
    Align, Context, FontId, Id, Rect, ScrollArea, Sense, Ui, UiBuilder, WidgetInfo, WidgetType,
    vec2,
};
use egui_phosphor::regular as icon;
use ferro_core::{
    Location,
    checksum::{self, relative, write_list},
    jobs::{Problem, Proof},
};
use ferro_vfs::{VPath, names::display};

const HEIGHT: f32 = 42.0;

pub struct Report {
    title: String,
    note: String,
    /// Paths, and what there is to know about them.
    lines: Vec<(String, String)>,
    /// Whether these are values that somebody may need, and not errors.
    has_values: bool,
    /// What goes to the clipboard.
    copied: String,
}

impl Report {
    fn errors(title: String, note: String, lines: Vec<(String, String)>) -> Self {
        let copied = lines.iter();
        let copied = copied.map(|(place, reason)| format!("{place}\t{reason}\n"));
        Self {
            title,
            note,
            copied: copied.collect(),
            lines,
            has_values: false,
        }
    }

    /// What is wrong with archives. `archives` are the ones that were checked.
    pub fn of_archives(archives: &[Location], problems: &[Problem]) -> Self {
        let names: Vec<_> = archives.iter().map(|top| name_of(top.file())).collect();
        let lines = problems.iter().map(|problem| {
            let inside = problem.path.relative_to(&archives[problem.archive].path);
            let inside = display(inside.unwrap_or_default()).into_owned();
            let name = &names[problem.archive];
            let place = match (inside.is_empty(), archives.len()) {
                (true, _) => name.clone(),
                (false, 1) => inside,
                (false, _) => format!("{name}/{inside}"),
            };
            (place, reason(problem))
        });
        let title = fill(t().damaged_title, &[&describe(&names)]);
        let note = fill(t().cannot_be_read, &[&problems.len()]);
        Self::errors(title, note, lines.collect())
    }

    /// Which files are not like their checksums.
    pub fn of_proofs(proofs: &[Proof], problems: &[Problem]) -> Self {
        let lines = problems.iter().map(|problem| {
            let list = &proofs[problem.archive].file().path;
            let folder = list.parent().unwrap_or_else(VPath::root);
            let place = relative(&folder, &problem.path);
            (display(&place).into_owned(), reason(problem))
        });
        let names = proofs
            .iter()
            .map(|proof| name_of(Some(proof.file().clone())));
        let names: Vec<_> = names.collect();
        let title = fill(t().damaged_title, &[&describe(&names)]);
        let note = fill(t().not_as_expected, &[&problems.len()]);
        Self::errors(title, note, lines.collect())
    }

    /// What has the same attributes as before. `items` is how many should have others.
    pub fn of_changes(folder: &VPath, problems: &[Problem], items: u64) -> Self {
        let lines = problems.iter().map(|problem| {
            let place = relative(folder, &problem.path);
            (display(&place).into_owned(), reason(problem))
        });
        let note = fill(t().not_changed, &[&problems.len(), &items]);
        Self::errors(t().not_changed_title.to_owned(), note, lines.collect())
    }

    /// Checksums of files, and where they were saved.
    pub fn of_sums(
        kind: checksum::Kind,
        folder: &VPath,
        sums: &[(VPath, String)],
        note: String,
    ) -> Self {
        let sums = sums.iter();
        let sums = sums.map(|(path, value)| (relative(folder, path), value.clone()));
        let sums: Vec<_> = sums.collect();
        let copied = write_list(kind, &sums).unwrap_or_default();
        let lines = sums.into_iter();
        let lines = lines.map(|(path, value)| (display(&path).into_owned(), value));
        Self {
            title: fill(t().sums_title, &[&name_of_kind(kind)]),
            note,
            lines: lines.collect(),
            has_values: true,
            copied: String::from_utf8_lossy(&copied).into_owned(),
        }
    }

    /// Draws the dialog. Returns whether it stays.
    pub fn show(&self, context: &Context, id: Id, is_new: bool) -> bool {
        let width = if self.has_values { 680.0 } else { 560.0 };
        let choice = window(context, id, width, &self.title, |ui| {
            note(ui, &self.note);
            ScrollArea::vertical()
                .max_height(HEIGHT * 8.0)
                .auto_shrink([false, true])
                .show_rows(ui, HEIGHT, self.lines.len(), |ui, rows| {
                    for (place, text) in &self.lines[rows] {
                        self.row(ui, place, text);
                    }
                });
            buttons(ui, |ui| {
                let close = primary_button(ui, t().close, false);
                if is_new {
                    close.request_focus();
                }
                if ui.button(t().copy_list).clicked() {
                    ui.ctx().copy_text(self.copied.clone());
                }
                close.clicked().then_some(Choice::Leave)
            })
        });
        choice.is_none()
    }

    fn row(&self, ui: &mut Ui, place: &str, text: &str) {
        let size = vec2(ui.available_width(), HEIGHT - ui.spacing().item_spacing.y);
        let (area, response) = ui.allocate_exact_size(size, Sense::hover());
        response.widget_info(|| {
            WidgetInfo::labeled(WidgetType::Label, true, format!("{place}: {text}"))
        });
        let (mut area, button) = area.split_left_right_at_x(area.right() - 34.0);
        if self.has_values {
            let label = fill(t().copy_checksum_of, &[&place]);
            let mut ui = ui.new_child(UiBuilder::new().max_rect(button));
            if icon_button_at(&mut ui, icon::COPY, &label, 28.0, false).clicked() {
                ui.ctx().copy_text(text.to_owned());
            }
        } else {
            area = area.union(button);
        }
        let (first, second) = area.split_top_bottom_at_fraction(0.5);
        let p = palette(ui);
        let write = |ui: &Ui, area: Rect, text: &str, font, color| {
            line(ui, area, text, font, color, Align::Min);
        };
        write(ui, first, place, FontId::proportional(13.5), p.text);
        match self.has_values {
            true => write(ui, second, text, FontId::monospace(12.0), p.dim),
            false => write(ui, second, text, FontId::proportional(12.0), p.danger),
        }
        // What does not fit can still be read.
        response.on_hover_text(format!("{place}\n{text}"));
    }
}

fn reason(problem: &Problem) -> String {
    format::error(&problem.error).replace('\n', " ")
}

fn name_of(file: Option<Location>) -> String {
    let name = file.as_ref().and_then(|file| file.path.name());
    display(name.unwrap_or_default()).into_owned()
}

/// The usual spelling.
pub fn name_of_kind(kind: checksum::Kind) -> &'static str {
    match kind {
        checksum::Kind::Crc32 => "CRC-32",
        checksum::Kind::Md5 => "MD5",
        checksum::Kind::Sha1 => "SHA-1",
        checksum::Kind::Sha256 => "SHA-256",
        checksum::Kind::Sha512 => "SHA-512",
        checksum::Kind::Blake3 => "BLAKE3",
    }
}
