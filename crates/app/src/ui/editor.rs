//! Changes a text file.

use super::{
    Page, complaint,
    dialogs::{Leave, buttons, window},
    find::FindBar,
    icon_button, line, note,
    pane::select,
    primary_button,
};
use crate::{
    app::Act,
    background::{Task, Wish},
    content::{self, Document, LineEnd},
    format,
    i18n::{fill, t},
    theme::{self, palette},
};
use egui::{
    Align, FontId, Frame, Id, Key, Label, Layout, Margin, Modifiers, Panel, RichText, ScrollArea,
    TextEdit, TextStyle, Ui, text::CCursor,
};
use egui_phosphor::regular as icon;
use ferro_core::Location;
use ferro_vfs::{
    Caps, Entry, ErrorKind, Kind, MetaChange, Need, Result, VfsError, WriteMode, WriteOptions,
};
use std::io::Write;

/// Larger texts make typing slow.
const LIMIT: u64 = 8 << 20;

pub struct Editor {
    place: Location,
    entry: Entry,
    loading: Option<Task<Document>>,
    document: Option<Document>,
    error: Option<VfsError>,
    /// The text on the disk.
    saved: String,
    is_changed: bool,
    saving: Option<(Task<()>, String)>,
    /// The user wants to leave, and there are changes.
    is_leaving: bool,
    find: FindBar,
    is_new: bool,
}

enum Farewell {
    Save,
    Discard,
    Stay,
}

impl Leave for Farewell {
    fn leave() -> Option<Self> {
        Some(Self::Stay)
    }
}

fn text_id() -> Id {
    Id::new("editor-text")
}

impl Editor {
    pub fn new(place: Location, entry: Entry, context: &egui::Context) -> Self {
        let from = place.clone();
        let load = move |wish: &Wish| {
            from.fs.prepare(Need::Contents, wish.stop())?;
            let (data, is_complete) = content::read_start(&from, LIMIT, |_| !wish.is_gone())?;
            if is_complete {
                Document::read(&data)
            } else {
                Err(ErrorKind::Unsupported.into())
            }
        };
        Self {
            loading: Some(Task::start_with(context, load)),
            place,
            entry,
            document: None,
            error: None,
            saved: String::new(),
            is_changed: false,
            saving: None,
            is_leaving: false,
            find: FindBar::new("editor-find"),
            is_new: true,
        }
    }

    fn poll(&mut self, acts: &mut Vec<Act>) {
        if let Some(result) = self.loading.as_ref().and_then(Task::poll) {
            self.loading = None;
            match result {
                Ok(document) => {
                    self.saved = document.text.clone();
                    self.document = Some(document);
                }
                Err(error) => self.error = Some(error),
            }
        }
        let result = self.saving.as_ref().and_then(|(task, _)| task.poll());
        if let (Some(result), Some((_, text))) = (&result, &mut self.saving) {
            match result {
                Ok(()) => {
                    self.saved = std::mem::take(text);
                    self.compare();
                    acts.push(Act::Changed(self.place.clone()));
                    if self.is_leaving && !self.is_changed {
                        acts.push(Act::ClosePage);
                    }
                }
                Err(error) => {
                    self.is_leaving = false;
                    let title = fill(t().save_failed, &[&format::name(&self.entry)]);
                    acts.push(Act::Complain(title, format::error(error)));
                }
            }
            self.saving = None;
        }
    }

    fn compare(&mut self) {
        let document = self.document.as_ref();
        self.is_changed = document.is_some_and(|document| document.text != self.saved);
    }

    fn save(&mut self, context: &egui::Context, acts: &mut Vec<Act>) {
        let Some(document) = self.document.as_ref().filter(|_| self.saving.is_none()) else {
            return;
        };
        match document.write() {
            Ok(data) => {
                let (place, entry) = (self.place.clone(), self.entry.clone());
                let work = move || replace(&place, &entry, &data);
                self.saving = Some((Task::start(context, work), document.text.clone()));
            }
            Err(error) => {
                self.is_leaving = false;
                let title = fill(t().save_failed, &[&format::name(&self.entry)]);
                acts.push(Act::Complain(title, format::error(&error)));
            }
        }
    }

    pub fn leave(&mut self, acts: &mut Vec<Act>) {
        if self.is_changed {
            self.is_leaving = true;
        } else {
            acts.push(Act::ClosePage);
        }
    }

    fn keys(&mut self, ui: &Ui, acts: &mut Vec<Act>) {
        let command = Modifiers::COMMAND;
        let pressed = |modifiers: Modifiers, key: Key| {
            ui.input_mut(|input| input.consume_key(modifiers, key))
        };
        if pressed(command, Key::S) || pressed(Modifiers::NONE, Key::F2) {
            self.save(ui.ctx(), acts);
        }
        if pressed(command, Key::F) {
            self.find.open();
        }
        if pressed(Modifiers::SHIFT, Key::F3) {
            self.find_next(ui, true);
        }
        if pressed(Modifiers::NONE, Key::F3) {
            self.find_next(ui, false);
        }
        if pressed(Modifiers::NONE, Key::Escape) {
            if self.find.close() {
                ui.memory_mut(|memory| memory.request_focus(text_id()));
            } else {
                self.leave(acts);
            }
        }
        if pressed(Modifiers::NONE, Key::F10) {
            self.leave(acts);
        }
    }

    /// Selects the next place with the words, counted from the text cursor.
    fn find_next(&mut self, ui: &Ui, backwards: bool) {
        if !self.find.is_open() {
            return self.find.open();
        }
        let Some(document) = &self.document else {
            return;
        };
        let words = &self.find.words;
        let state = TextEdit::load_state(ui.ctx(), text_id()).unwrap_or_default();
        let range = state.cursor.char_range().unwrap_or_default();
        let [from, to] = range.sorted_cursors().map(|cursor: CCursor| cursor.index);
        let position = if backwards { from } else { to };
        let place = find(&document.text, words, position, backwards);
        self.find.not_found = place.is_none();
        if let Some(place) = place {
            select(ui, text_id(), place, place + words.chars().count());
            ui.data_mut(|data| data.insert_temp(text_id().with("reveal"), true));
        }
    }

    fn header(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let p = palette(ui);
            ui.label(
                RichText::new(icon::PENCIL_SIMPLE)
                    .size(18.0)
                    .color(p.accent_text),
            );
            let name = RichText::new(format::name(&self.entry)).font(theme::semibold(14.0));
            ui.add(Label::new(name).truncate())
                .on_hover_text(format::location(&self.place));
            if self.is_changed {
                ui.label(RichText::new(format!("• {}", t().changed_note)).color(p.warning));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if super::bars::close_button(ui) {
                    self.leave(acts);
                }
                if icon_button(ui, icon::MAGNIFYING_GLASS, t().find, 28.0).clicked() {
                    self.find.open();
                }
                ui.add_space(6.0);
                let can_save = self.is_changed && self.saving.is_none();
                let save = ui.add_enabled_ui(can_save, |ui| primary_button(ui, t().save, false));
                if save.inner.clicked() {
                    self.save(ui.ctx(), acts);
                }
                if self.saving.is_some() {
                    ui.spinner();
                }
            });
        });
    }

    fn status(&self, ui: &mut Ui) {
        let Some(document) = &self.document else {
            return;
        };
        let state = TextEdit::load_state(ui.ctx(), text_id()).unwrap_or_default();
        let position = state
            .cursor
            .char_range()
            .map_or(0, |range| range.primary.index);
        let before = document.text.chars().take(position);
        let (mut row, mut column) = (1, 1);
        for character in before {
            if character == '\n' {
                (row, column) = (row + 1, 1);
            } else {
                column += 1;
            }
        }
        let line_end = match document.line_end {
            LineEnd::Unix => "LF",
            LineEnd::Windows => "CRLF",
        };
        let text = format!(
            "{row}:{column}  ·  {}  ·  {line_end}",
            document.encoding.name()
        );
        let area = ui.available_rect_before_wrap();
        let color = palette(ui).dim;
        line(
            ui,
            area,
            &text,
            FontId::proportional(12.0),
            color,
            Align::Min,
        );
    }

    fn body(&mut self, ui: &mut Ui) {
        if let Some(error) = &self.error {
            let text = if error.kind == ErrorKind::Unsupported {
                fill(t().not_editable, &[&(LIMIT >> 20)])
            } else {
                format::error(error)
            };
            return complaint(ui, &text);
        }
        let Some(document) = &mut self.document else {
            ui.centered_and_justified(|ui| ui.spinner());
            return;
        };
        let mut is_edited = false;
        ScrollArea::both().auto_shrink(false).show(ui, |ui| {
            let output = TextEdit::multiline(&mut document.text)
                .id(text_id())
                .font(TextStyle::Monospace)
                .frame(Frame::NONE)
                .lock_focus(true)
                .desired_width(f32::INFINITY)
                .min_size(ui.available_size())
                .show(ui);
            if std::mem::take(&mut self.is_new) {
                output.response.request_focus();
                select(ui, text_id(), 0, 0);
            }
            is_edited = output.response.changed();
            let reveal = text_id().with("reveal");
            if ui
                .data_mut(|data| data.remove_temp::<bool>(reveal))
                .is_some()
                && let Some(range) = output.cursor_range
            {
                let place = output.galley.pos_from_cursor(range.primary);
                let place = place.translate(output.galley_pos.to_vec2());
                ui.scroll_to_rect(place.expand(80.0), None);
            }
        });
        if is_edited {
            self.compare();
        }
    }

    fn farewell(&mut self, context: &egui::Context, acts: &mut Vec<Act>) {
        if !self.is_leaving || self.saving.is_some() {
            return;
        }
        let title = fill(t().unsaved_title, &[&format::name(&self.entry)]);
        let choice = window(context, Id::new("unsaved"), 420.0, &title, |ui| {
            note(ui, format::location(&self.place));
            buttons(ui, |ui| {
                let mut choice = None;
                if primary_button(ui, t().save, false).clicked() {
                    choice = Some(Farewell::Save);
                }
                if ui.button(t().discard).clicked() {
                    choice = Some(Farewell::Discard);
                }
                if ui.button(t().cancel).clicked() {
                    choice = Some(Farewell::Stay);
                }
                choice
            })
        });
        match choice {
            Some(Farewell::Save) => self.save(context, acts),
            Some(Farewell::Discard) => acts.push(Act::ClosePage),
            Some(Farewell::Stay) => self.is_leaving = false,
            None => {}
        }
    }
}

impl Page for Editor {
    fn show(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        self.poll(acts);
        if !self.is_leaving {
            self.keys(ui, acts);
        }
        let frame = |vertical: i8| Frame::new().inner_margin(Margin::symmetric(14, vertical));
        Panel::top("editor-header")
            .exact_size(44.0)
            .frame(frame(4))
            .show_inside(ui, |ui| self.header(ui, acts));
        Panel::bottom("editor-status")
            .exact_size(28.0)
            .frame(frame(2))
            .show_inside(ui, |ui| self.status(ui));
        if self.find.is_open() {
            Panel::top("editor-find-bar")
                .exact_size(42.0)
                .frame(frame(6))
                .show_inside(ui, |ui| {
                    if let Some(backwards) = self.find.show(ui) {
                        self.find_next(ui, backwards);
                    }
                });
        }
        egui::CentralPanel::default()
            .frame(frame(8))
            .show_inside(ui, |ui| self.body(ui));
        self.farewell(&ui.ctx().clone(), acts);
    }

    fn is_idle(&self) -> bool {
        self.loading.is_none() && self.saving.is_none()
    }

    fn has_changes(&self) -> bool {
        self.is_changed
    }

    fn want_to_leave(&mut self, acts: &mut Vec<Act>) {
        self.leave(acts);
    }
}

/// Position of the words in characters, ignoring case. Goes on at the other end
/// if there is nothing between `from` and the end.
fn find(text: &str, words: &str, from: usize, backwards: bool) -> Option<usize> {
    // Lower case can have another length, so characters are compared one by one.
    let fold = |c: char| c.to_lowercase().next().unwrap_or(c);
    let text: Vec<char> = text.chars().map(fold).collect();
    let words: Vec<char> = words.chars().map(fold).collect();
    if words.is_empty() || words.len() > text.len() {
        return None;
    }
    let count = text.len() - words.len() + 1;
    let is_match = |&start: &usize| text[start..start + words.len()] == words[..];
    if backwards {
        let from = from.min(count);
        (0..from).rev().chain((from..count).rev()).find(is_match)
    } else {
        let from = from.min(count);
        (from..count).chain(0..from).find(is_match)
    }
}

/// Writes a file so that the old contents survive if something goes wrong.
fn replace(place: &Location, entry: &Entry, data: &[u8]) -> Result<()> {
    let (fs, path) = (&place.fs, &place.path);
    let write = |path: &ferro_vfs::VPath, mode| -> Result<()> {
        let mut stream = fs.open_write(path, &WriteOptions::new(mode))?;
        stream.write_all(data)?;
        stream.finish()
    };
    if fs.caps().has(Caps::APPEARS_COMPLETE) {
        let mut options = WriteOptions::new(WriteMode::Overwrite);
        options.meta.mode = entry.mode;
        options.size = Some(data.len() as u64);
        let mut stream = fs.open_write(path, &options)?;
        stream.write_all(data)?;
        return stream.finish();
    }
    let Some(parent) = path.parent().filter(|_| entry.kind == Kind::File) else {
        // Replacing a link would leave the file it leads to as it is.
        return write(path, WriteMode::Overwrite);
    };
    let new = parent.child(&format!(".{}.ferro-new", entry.name));
    let result = match write(&new, WriteMode::Overwrite) {
        Ok(()) => {
            let change = MetaChange {
                mode: entry.mode,
                modified: None,
            };
            // Not everywhere possible, and not worth losing the text.
            let _ = fs.set_meta(&new, &change);
            fs.rename(&new, path, true)
        }
        Err(error) => Err(error),
    };
    if let Err(error) = &result {
        let _ = fs.remove_file(&new);
        // The folder can be protected while the file is not. After any other
        // error, writing to the file itself could destroy it.
        if error.kind == ErrorKind::PermissionDenied {
            return write(path, WriteMode::Overwrite);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_found_in_both_directions() {
        let text = "Eins zwei EINS drei";
        assert_eq!(find(text, "eins", 0, false), Some(0));
        assert_eq!(find(text, "eins", 4, false), Some(10));
        assert_eq!(find(text, "eins", 14, false), Some(0));
        assert_eq!(find(text, "eins", 10, true), Some(0));
        assert_eq!(find(text, "eins", 0, true), Some(10));
        assert_eq!(find("中文字", "文", 0, false), Some(1));
        assert_eq!(find("a", "ab", 0, false), None);
        assert_eq!(find("a", "", 0, false), None);
    }
}
