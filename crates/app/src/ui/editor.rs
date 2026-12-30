//! Changes a text file.

use super::{
    Page,
    colored::{Painter, syntaxes},
    complaint,
    dialogs::{Leave, buttons, window},
    failure, fields,
    find::{FindBar, GoBar, Outcome, Step},
    header::Header,
    icon_button, line, note,
    pane::select,
    primary_button, text_width,
    zoom::{self, Look},
};
use crate::{
    app::Act,
    background::{Task, Wish},
    content::{self, Document, LineEnd},
    format,
    i18n::{fill, t},
    syntax::Colors,
    theme::{self, palette},
};
use egui::{
    Align, FontId, Frame, Galley, Id, Key, Label, Margin, Modifiers, Panel, Rangef, RichText,
    ScrollArea, TextBuffer, TextEdit, TextStyle, Ui,
    text::{CCursor, LayoutJob},
    text_selection::visuals::paint_text_selection,
    vec2,
};
use egui_phosphor::regular as icon;
use ferro_core::{Location, room};
use ferro_vfs::{Entry, ErrorKind, Need, VfsError};
use std::{ops::Range, sync::Arc};

/// Larger texts make typing slow.
const LIMIT: u64 = 8 << 20;

pub struct Editor {
    place: Location,
    entry: Entry,
    loading: Option<Task<Document>>,
    document: Option<Document>,
    colors: Option<Colors>,
    painter: Painter,
    error: Option<VfsError>,
    /// The text on the disk.
    saved: String,
    is_changed: bool,
    saving: Option<(Task<()>, String)>,
    /// The user wants to leave, and there are changes.
    is_leaving: bool,
    find: FindBar,
    go: GoBar,
    is_new: bool,
    shown: Option<Shown>,
}

/// The text as it was on the screen the last time.
struct Shown {
    galley: Arc<Galley>,
    zoom: f32,
    /// How far it was scrolled, and what fits.
    offset: f32,
    height: f32,
}

impl Shown {
    /// How far to scroll after the size of the text has changed. The row at the top stays
    /// there, unless the cursor would get out of sight.
    fn offset_for(&self, galley: &Galley, cursor: Option<CCursor>) -> f32 {
        let top = self.galley.cursor_from_pos(vec2(0.0, self.offset));
        let (old, new) = [&*self.galley, galley]
            .map(|galley| galley.pos_from_cursor(top))
            .into();
        let hidden = ((self.offset - old.top()) / old.height()).clamp(0.0, 1.0);
        let offset = new.top() + hidden * new.height();
        let Some(cursor) = cursor else { return offset };
        let was = self.galley.pos_from_cursor(cursor);
        let was_visible = was.bottom() > self.offset && was.top() < self.offset + self.height;
        let below = galley.pos_from_cursor(cursor).bottom() + 4.0 - self.height;
        match was_visible {
            true => offset.max(below),
            false => offset,
        }
    }
}

/// What the user wants to do with changes when they leave.
pub(super) enum Farewell {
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
            colors: None,
            painter: Painter::default(),
            error: None,
            saved: String::new(),
            is_changed: false,
            saving: None,
            is_leaving: false,
            find: FindBar::new("editor-find"),
            go: GoBar::new("editor-go"),
            is_new: true,
            shown: None,
        }
    }

    fn poll(&mut self, context: &egui::Context, acts: &mut Vec<Act>) {
        if let Some(result) = self.loading.as_ref().and_then(Task::poll) {
            self.loading = None;
            match result {
                Ok(document) => {
                    self.saved = document.text.clone();
                    let name = format::name(&self.entry);
                    self.colors = Some(Colors::new(context, &name, &document.text));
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
                let work = move || {
                    let size = data.len() as u64;
                    content::replace(&place, &entry, &data)
                        .map_err(|error| room::explain(error, &place, Some((size, false))))
                };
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
        acts.extend(zoom::keys(ui).map(Act::ZoomTexts));
        let command = Modifiers::COMMAND;
        let pressed = |modifiers: Modifiers, key: Key| {
            ui.input_mut(|input| input.consume_key(modifiers, key))
        };
        if pressed(command, Key::S) || pressed(Modifiers::NONE, Key::F2) {
            self.save(ui.ctx(), acts);
        }
        if pressed(command, Key::F) {
            self.open_find(ui, false);
        }
        if pressed(command, Key::H) || pressed(command, Key::R) {
            self.open_find(ui, true);
        }
        if pressed(command, Key::G) {
            self.find.close();
            self.go.open();
        }
        if pressed(Modifiers::SHIFT, Key::F3) {
            self.find_next(ui, true);
        }
        if pressed(Modifiers::NONE, Key::F3) {
            self.find_next(ui, false);
        }
        if pressed(Modifiers::NONE, Key::Escape) {
            if self.find.close() || self.go.close() {
                ui.memory_mut(|memory| memory.request_focus(text_id()));
            } else {
                self.leave(acts);
            }
        }
        if pressed(Modifiers::NONE, Key::F10) {
            self.leave(acts);
        }
    }

    /// What is selected, in bytes.
    fn selection(&self, ui: &Ui) -> Range<usize> {
        let text = self.document.as_ref().map_or("", |document| &document.text);
        let state = TextEdit::load_state(ui.ctx(), text_id()).unwrap_or_default();
        let range = state.cursor.char_range().unwrap_or_default();
        let [from, to] = range.sorted_cursors().map(|cursor: CCursor| {
            let place = text.char_indices().nth(cursor.index);
            place.map_or(text.len(), |(at, _)| at)
        });
        from..to
    }

    /// Selects a part of the text and makes sure that it can be seen.
    fn select(&self, ui: &Ui, place: Range<usize>) {
        let Some(document) = &self.document else {
            return;
        };
        let start = document.text[..place.start].chars().count();
        let length = document.text[place].chars().count();
        select(ui, text_id(), start, start + length);
        ui.data_mut(|data| data.insert_temp(text_id().with("reveal"), true));
    }

    /// Opens the bar with the words that are selected.
    fn open_find(&mut self, ui: &Ui, is_replacing: bool) {
        let selection = self.selection(ui);
        let words = self.document.as_ref().map(|it| &it.text[selection]);
        if let Some(words) = words.filter(|words| !words.is_empty() && !words.contains('\n')) {
            self.find.words = words.to_owned();
        }
        self.go.close();
        match is_replacing {
            true => self.find.open_replace(),
            false => self.find.open(),
        }
    }

    /// Selects the next place with the words, counted from the text cursor.
    fn find_next(&mut self, ui: &Ui, backwards: bool) {
        if !self.find.is_open() {
            return self.open_find(ui, false);
        }
        let selection = self.selection(ui);
        let (Some(document), Some(words)) = (&self.document, self.find.words()) else {
            return;
        };
        let from = if backwards {
            selection.start
        } else {
            selection.end
        };
        let place = words.find(&document.text, from, backwards);
        self.find.outcome = place.is_none().then_some(Outcome::NotFound);
        if let Some(place) = place {
            self.select(ui, place);
        }
    }

    /// Replaces the words if they are selected, and goes to the next ones.
    fn replace(&mut self, ui: &Ui) {
        let selection = self.selection(ui);
        let (Some(document), Some(words)) = (&self.document, self.find.words()) else {
            return;
        };
        let new = words.replacement(&document.text, selection.clone(), &self.find.replacement);
        if let Some(new) = new {
            let mut text = document.text.clone();
            text.replace_range(selection.clone(), &new);
            let end = selection.start + new.len();
            self.change(ui, text, end..end);
        }
        self.find_next(ui, false);
    }

    fn replace_all(&mut self, ui: &Ui) {
        let (Some(document), Some(words)) = (&self.document, self.find.words()) else {
            return;
        };
        let (text, count) = words.replace_all(&document.text, &self.find.replacement);
        self.find.outcome = Some(match count {
            0 => Outcome::NotFound,
            count => Outcome::Replaced(count),
        });
        if count > 0 {
            let place = self.selection(ui).start.min(text.len());
            let place = text.floor_char_boundary(place);
            self.change(ui, text, place..place);
        }
    }

    /// Puts another text in the place of the old one, in a single step that can be undone.
    fn change(&mut self, ui: &Ui, text: String, selection: Range<usize>) {
        let Some(document) = &mut self.document else {
            return;
        };
        let mut state = TextEdit::load_state(ui.ctx(), text_id()).unwrap_or_default();
        let mut undoer = state.undoer();
        let old = std::mem::replace(&mut document.text, text);
        undoer.add_undo(&(state.cursor.char_range().unwrap_or_default(), old));
        self.select(ui, selection);
        // It knows the new selection now.
        state = TextEdit::load_state(ui.ctx(), text_id()).unwrap_or_default();
        let text = self.document.as_ref().map(|document| document.text.clone());
        let range = state.cursor.char_range().unwrap_or_default();
        undoer.add_undo(&(range, text.unwrap_or_default()));
        state.set_undoer(undoer);
        state.store(ui.ctx(), text_id());
        self.compare();
    }

    /// Goes to a line, and to a column in it if there are two numbers.
    fn go_to(&mut self, ui: &Ui, place: &str) {
        let Some(document) = &self.document else {
            return;
        };
        let mut numbers = place
            .split(':')
            .map(|number| number.trim().parse::<usize>());
        let Some(Ok(line)) = numbers.next() else {
            return;
        };
        let column = numbers.next().and_then(Result::ok).unwrap_or(1);
        let lines = document.text.split_inclusive('\n');
        let start: usize = lines.take(line.saturating_sub(1)).map(str::len).sum();
        let line = document.text[start..].lines().next().unwrap_or_default();
        let character = line.char_indices().nth(column.saturating_sub(1));
        let place = start + character.map_or(line.len(), |(at, _)| at);
        self.select(ui, place..place);
        self.go.close();
        ui.memory_mut(|memory| memory.request_focus(text_id()));
    }

    fn title(&mut self, ui: &mut Ui, _acts: &mut Vec<Act>) {
        let p = palette(ui);
        let symbol = RichText::new(icon::PENCIL_SIMPLE).size(18.0);
        ui.label(symbol.color(p.accent_text));
        let note = format!("• {}", t().changed_note);
        let mut room = ui.available_width();
        if self.is_changed {
            let font = TextStyle::Body.resolve(ui.style());
            room -= text_width(ui, &note, font) + ui.spacing().item_spacing.x;
        }
        ui.scope(|ui| {
            ui.set_max_width(room);
            let name = RichText::new(format::name(&self.entry)).font(theme::semibold(14.0));
            ui.add(Label::new(name).truncate())
                .on_hover_text(format::location(&self.place));
        });
        if self.is_changed {
            ui.label(RichText::new(note).color(p.warning));
        }
    }

    fn options(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        if self.document.is_some() {
            acts.extend(zoom::choose(ui).map(Act::ZoomTexts));
        }
        if let Some(colors) = &self.colors {
            syntaxes(ui, "editor-syntax", colors);
        }
    }

    fn buttons(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        if self.saving.is_some() {
            ui.spinner();
        }
        let can_save = self.is_changed && self.saving.is_none();
        let save = ui.add_enabled_ui(can_save, |ui| primary_button(ui, t().save, false));
        if save.inner.clicked() {
            self.save(ui.ctx(), acts);
        }
        ui.add_space(6.0);
        if icon_button(ui, icon::ARROWS_LEFT_RIGHT, t().replace, 28.0).clicked() {
            self.open_find(ui, true);
        }
        if icon_button(ui, icon::MAGNIFYING_GLASS, t().find, 28.0).clicked() {
            self.open_find(ui, false);
        }
        if super::bars::close_button(ui) {
            self.leave(acts);
        }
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

    fn body(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        if let Some(error) = &self.error {
            return if error.kind == ErrorKind::Unsupported {
                complaint(ui, &fill(t().not_editable, &[&(LIMIT >> 20)]))
            } else {
                failure(ui, error, acts)
            };
        }
        let Some(document) = &mut self.document else {
            ui.centered_and_justified(|ui| ui.spinner());
            return;
        };
        let wheel = zoom::wheel(ui, ui.available_rect_before_wrap());
        acts.extend(wheel.map(Act::ZoomTexts));
        let look = Look::of(ui);
        let mut is_edited = false;
        let (colors, painter) = (&self.colors, &mut self.painter);
        let state = TextEdit::load_state(ui.ctx(), text_id());
        let selection = state.and_then(|state| state.cursor.char_range());
        let has_keyboard = ui.memory(|memory| memory.has_focus(text_id()));
        let selection = selection.filter(|_| !has_keyboard);
        let mut layout = |ui: &Ui, text: &dyn TextBuffer, width: f32| {
            let p = palette(ui);
            let color = ui.visuals().widgets.inactive.text_color();
            let job = LayoutJob::simple(text.as_str().to_owned(), look.font.clone(), color, width);
            let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
            let Some(colors) = colors else {
                return galley;
            };
            colors.set_text(text.as_str());
            let visible = ui.clip_rect().y_range();
            let top = ui.max_rect().top();
            let visible = Rangef::new(visible.min - top, visible.max - top);
            let mut galley = painter.paint(galley, visible, colors, p);
            // Without the keyboard, egui does not show what is selected.
            if let Some(selection) = &selection {
                paint_text_selection(&mut galley, ui.visuals(), selection, None);
            }
            galley
        };
        let shown = ScrollArea::both().auto_shrink(false).show(ui, |ui| {
            let edit = TextEdit::multiline(&mut document.text)
                .font(look.font.clone())
                .layouter(&mut layout)
                .frame(Frame::NONE)
                .lock_focus(true)
                .desired_width(f32::INFINITY)
                .min_size(ui.available_size());
            let output = fields::text(ui, text_id(), edit);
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
            output
        });
        let (mut state, height) = (shown.state, shown.inner_rect.height());
        let galley = shown.inner.galley;
        if let Some(last) = self.shown.take().filter(|last| last.zoom != look.zoom) {
            let cursor = shown.inner.state.cursor.char_range();
            let offset = last.offset_for(&galley, cursor.map(|range| range.primary));
            state.offset.y = offset.clamp(0.0, (shown.content_size.y - height).max(0.0));
            state.store(ui.ctx(), shown.id);
            ui.ctx().request_discard("the text has another size");
        }
        self.shown = Some(Shown {
            galley,
            zoom: look.zoom,
            offset: state.offset.y,
            height,
        });
        if is_edited {
            self.compare();
        }
    }

    fn farewell(&mut self, context: &egui::Context, acts: &mut Vec<Act>) {
        if !self.is_leaving || self.saving.is_some() {
            return;
        }
        let name = format::name(&self.entry);
        let choice = farewell(context, &name, &format::location(&self.place));
        match choice {
            Some(Farewell::Save) => self.save(context, acts),
            Some(Farewell::Discard) => acts.push(Act::ClosePage),
            Some(Farewell::Stay) => self.is_leaving = false,
            None => {}
        }
    }
}

impl Page for Editor {
    fn places(&self) -> Vec<&Location> {
        vec![&self.place]
    }

    fn show(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        self.poll(&ui.ctx().clone(), acts);
        if !self.is_leaving {
            self.keys(ui, acts);
        }
        let frame = |vertical: i8| Frame::new().inner_margin(Margin::symmetric(14, vertical));
        let state = (
            self.document.is_some(),
            self.colors.is_some(),
            self.saving.is_some(),
        );
        let header = Header {
            title: Self::title,
            options: Self::options,
            buttons: Self::buttons,
        };
        header.show(ui, "editor", state, self, acts);
        Panel::bottom("editor-status")
            .exact_size(28.0)
            .frame(frame(2))
            .show_inside(ui, |ui| self.status(ui));
        if self.find.is_open() {
            Panel::top("editor-find-bar")
                .exact_size(self.find.height())
                .frame(frame(6))
                .show_inside(ui, |ui| match self.find.show(ui, false) {
                    Some(Step::Next) => self.find_next(ui, false),
                    Some(Step::Previous) => self.find_next(ui, true),
                    Some(Step::Replace) => self.replace(ui),
                    Some(Step::ReplaceAll) => self.replace_all(ui),
                    None => {}
                });
        }
        if self.go.is_open() {
            Panel::top("editor-go-bar")
                .exact_size(42.0)
                .frame(frame(6))
                .show_inside(ui, |ui| {
                    if let Some(place) = self.go.show(ui, t().go_to_line) {
                        self.go_to(ui, &place);
                    }
                });
        }
        egui::CentralPanel::default()
            .frame(frame(8))
            .show_inside(ui, |ui| self.body(ui, acts));
        self.farewell(&ui.ctx().clone(), acts);
    }

    fn is_idle(&self) -> bool {
        let is_busy = self.colors.as_ref().is_some_and(Colors::is_busy);
        self.loading.is_none() && self.saving.is_none() && !is_busy
    }

    fn has_changes(&self) -> bool {
        self.is_changed
    }

    fn want_to_leave(&mut self, acts: &mut Vec<Act>) {
        self.leave(acts);
    }
}

/// Asks what to do with changes that were not saved.
pub(super) fn farewell(context: &egui::Context, name: &str, place: &str) -> Option<Farewell> {
    let title = fill(t().unsaved_title, &[&name]);
    window(context, Id::new("unsaved"), 420.0, &title, |ui| {
        note(ui, place);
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
    })
}
