//! Shows two files side by side, and how they differ.

mod bytes;
mod comparing;
mod text;

use self::{bytes::ByteView, comparing::Comparing, text::TextView};
use super::{
    Page,
    bars::close_button,
    colored::parts,
    editor::{Farewell, farewell},
    header::Header,
    icon_button, icon_button_with, primary_button,
    scroll::Scroll,
    zoom::{self, Look},
};
use crate::{
    app::Act,
    background::{Task, Wish},
    content::{self, Document, ENCODINGS},
    format,
    i18n::{fill, t},
    syntax::{Colors, Piece},
    theme::{self, palette},
};
use egui::{
    Align, Button, CentralPanel, Color32, ComboBox, Context, FontId, Frame, Key, Label, Layout,
    Margin, Modifiers, Panel, Rect, RichText, TextFormat, Ui, pos2, text::LayoutJob,
};
use egui_phosphor::regular as icon;
use encoding_rs::Encoding;
use ferro_core::{
    Location,
    diff::{Options, Texts, to_lines},
    encoding::is_binary,
    sync::{Pair, Side},
};
use ferro_memory::Doing;
use ferro_vfs::{Caps, Entry, ErrorKind, Need, VfsError};
use std::ops::Range;

/// Larger files are compared byte by byte only.
const TEXT_LIMIT: u64 = 32 << 20;

#[derive(Debug, Clone)]
pub struct File {
    pub place: Location,
    pub entry: Entry,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Mode {
    Text,
    Bytes,
}

/// A file that could not be read.
type Failure = (Side, VfsError);
/// Nothing if the files are no texts.
type Found = Result<Option<TextView>, Failure>;

/// A file that is being written.
struct Saving {
    task: Task<()>,
    /// The state of the text that it gets.
    state: u64,
    size: u64,
}

pub struct ComparePage {
    files: Pair<File>,
    /// `None` until it is known what the files are.
    mode: Option<Mode>,
    loading: Option<Task<Found>>,
    text: Option<TextView>,
    bytes: Option<ByteView>,
    failure: Option<Failure>,
    options: Options,
    /// What the user chose instead of what was found out.
    encodings: Pair<Option<&'static Encoding>>,
    saving: Pair<Option<Saving>>,
    /// Files that were just written and are known already.
    written: Vec<Location>,
    /// The user wants to leave, and there are changes.
    is_leaving: bool,
}

impl ComparePage {
    pub fn new(files: Pair<File>, context: &Context) -> Self {
        let mut page = Self {
            files,
            mode: None,
            loading: None,
            text: None,
            bytes: None,
            failure: None,
            options: Options::default(),
            encodings: Pair::default(),
            saving: Pair::default(),
            written: Vec::new(),
            is_leaving: false,
        };
        page.load(context);
        page
    }

    /// Reads the files, unless changes would get lost.
    fn load(&mut self, context: &Context) {
        if self.has_changes() || self.is_saving() {
            return;
        }
        let _busy = ferro_memory::doing(Doing::Comparing);
        let (files, options) = (self.files.clone(), self.options);
        let encodings = self.encodings;
        let owned = context.clone();
        let load = move |wish: &Wish| Ok(read(&files, encodings, options, &owned, wish));
        self.failure = None;
        self.bytes = None;
        self.loading = Some(Task::start_with(context, load));
    }

    fn poll(&mut self, context: &Context) {
        if let Some(result) = self.loading.as_ref().and_then(Task::poll) {
            self.loading = None;
            match result {
                Ok(Ok(Some(mut text))) => {
                    if let Some(old) = &self.text {
                        text.stay_at(old);
                    }
                    for side in Side::BOTH {
                        if !self.files[side].place.fs.caps().has(Caps::WRITE) {
                            text.forbid(side);
                        }
                    }
                    self.text = Some(text);
                    self.mode.get_or_insert(Mode::Text);
                }
                Ok(Ok(None)) => {
                    self.text = None;
                    self.mode = Some(Mode::Bytes);
                }
                Ok(Err(failure)) => self.failure = Some(failure),
                Err(error) => self.failure = Some((Side::Left, error)),
            }
        }
        if self.mode == Some(Mode::Bytes) && self.failure.is_none() {
            let start = || ByteView::new(&self.files, context);
            self.bytes.get_or_insert_with(start);
        }
        if let Some(text) = &mut self.text {
            text.poll();
        }
        if let Some(bytes) = &mut self.bytes {
            bytes.poll(context);
        }
    }

    fn is_saving(&self) -> bool {
        self.saving.left.is_some() || self.saving.right.is_some()
    }

    /// Writes a file if it was changed.
    fn save(&mut self, side: Side, context: &Context, acts: &mut Vec<Act>) {
        let Some(text) = self.text.as_ref().filter(|text| text.is_changed(side)) else {
            return;
        };
        if self.saving[side].is_some() {
            return;
        }
        let (data, state) = text.contents(side);
        match data {
            Ok(data) => {
                let File { place, entry } = self.files[side].clone();
                let size = data.len() as u64;
                let work = move || content::replace(&place, &entry, &data);
                let task = Task::start(context, work);
                self.saving[side] = Some(Saving { task, state, size });
            }
            Err(error) => self.complain(side, &error, acts),
        }
    }

    fn save_all(&mut self, context: &Context, acts: &mut Vec<Act>) {
        for side in Side::BOTH {
            self.save(side, context, acts);
        }
    }

    fn complain(&mut self, side: Side, error: &VfsError, acts: &mut Vec<Act>) {
        self.is_leaving = false;
        let title = fill(t().save_failed, &[&format::name(&self.files[side].entry)]);
        acts.push(Act::Complain(title, format::error(error)));
    }

    /// Looks whether files were written.
    fn poll_saving(&mut self, acts: &mut Vec<Act>) {
        for side in Side::BOTH {
            let Some(saving) = self.saving[side].take() else {
                continue;
            };
            let Some(result) = saving.task.poll() else {
                self.saving[side] = Some(saving);
                continue;
            };
            match result {
                Ok(()) => {
                    if let Some(text) = &mut self.text {
                        text.set_saved(side, saving.state);
                    }
                    self.files[side].entry.size = saving.size;
                    // The bytes are not the ones that were compared.
                    self.bytes = None;
                    let place = self.files[side].place.clone();
                    self.written.push(place.clone());
                    acts.push(Act::Changed(place));
                }
                Err(error) => self.complain(side, &error, acts),
            }
            if self.is_leaving && !self.has_changes() && !self.is_saving() {
                acts.push(Act::ClosePage);
            }
        }
    }

    fn leave(&mut self, acts: &mut Vec<Act>) {
        match self.has_changes() || self.is_saving() {
            true => self.is_leaving = true,
            false => acts.push(Act::ClosePage),
        }
    }

    /// Asks what to do with changes when the user leaves.
    fn ask(&mut self, context: &Context, acts: &mut Vec<Act>) {
        if !self.is_leaving || self.is_saving() || !self.has_changes() {
            return;
        }
        let is_changed = |side: &Side| self.is_changed(*side);
        let changed: Vec<_> = Side::BOTH.into_iter().filter(is_changed).collect();
        let name = |side: &Side| format::name(&self.files[*side].entry);
        let mut names: Vec<_> = changed.iter().map(name).collect();
        names.dedup();
        let place = |side: &Side| format::location(&self.files[*side].place);
        let places: Vec<_> = changed.iter().map(place).collect();
        match farewell(context, &names.join(", "), &places.join("\n")) {
            Some(Farewell::Save) => self.save_all(context, acts),
            Some(Farewell::Discard) => acts.push(Act::ClosePage),
            Some(Farewell::Stay) => self.is_leaving = false,
            None => {}
        }
    }

    fn is_changed(&self, side: Side) -> bool {
        self.text.as_ref().is_some_and(|text| text.is_changed(side))
    }

    /// Goes to another difference.
    fn go(&mut self, step: isize) {
        match (self.mode, &mut self.text, &mut self.bytes) {
            (Some(Mode::Text), Some(text), _) => text.go(step),
            (Some(Mode::Bytes), _, Some(bytes)) => bytes.go(step),
            _ => {}
        }
    }

    /// Which difference is the current one, and how many there are.
    fn position(&self) -> (Option<usize>, usize) {
        match (self.mode, &self.text, &self.bytes) {
            (Some(Mode::Text), Some(text), _) => text.position(),
            (Some(Mode::Bytes), _, Some(bytes)) => bytes.position(),
            _ => (None, 0),
        }
    }

    fn scroll(&mut self, rows: i64) {
        let scroll: Option<&mut Scroll> = match self.mode {
            Some(Mode::Text) => self.text.as_mut().map(|text| &mut text.rows),
            Some(Mode::Bytes) => self.bytes.as_mut().map(|bytes| &mut bytes.rows),
            None => None,
        };
        if let Some(scroll) = scroll {
            scroll.by(rows);
        }
    }

    fn keys(&mut self, ui: &Ui, acts: &mut Vec<Act>) {
        if egui::Popup::is_any_open(ui.ctx()) {
            return;
        }
        acts.extend(zoom::keys(ui).map(Act::ZoomTexts));
        let press = |modifiers: Modifiers, key: Key| {
            ui.input_mut(|input| input.consume_key(modifiers, key))
        };
        for (key, step) in [(Key::ArrowUp, -1), (Key::ArrowDown, 1)] {
            if press(Modifiers::ALT, key) {
                self.go(step);
            }
        }
        if press(Modifiers::NONE, Key::Escape) || press(Modifiers::NONE, Key::F10) {
            return self.leave(acts);
        }
        if press(Modifiers::COMMAND, Key::S) || press(Modifiers::NONE, Key::F2) {
            self.save_all(ui.ctx(), acts);
        }
        if self.mode == Some(Mode::Text)
            && let Some(text) = &mut self.text
        {
            for (key, to) in [(Key::ArrowRight, Side::Right), (Key::ArrowLeft, Side::Left)] {
                if press(Modifiers::ALT, key) {
                    text.copy(to, false);
                }
            }
            let is_redo = press(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
            if is_redo || press(Modifiers::COMMAND, Key::Y) {
                text.redo();
            }
            if press(Modifiers::COMMAND, Key::Z) {
                text.undo();
            }
        }
        if press(Modifiers::COMMAND, Key::R) {
            self.load(ui.ctx());
        }
        for (key, mode) in [(Key::Num1, Mode::Text), (Key::Num2, Mode::Bytes)] {
            if press(Modifiers::NONE, key) {
                self.set_mode(mode);
            }
        }
        let page = 20;
        let moves = [
            (Key::ArrowUp, -1),
            (Key::ArrowDown, 1),
            (Key::PageUp, -page),
            (Key::PageDown, page),
            (Key::Space, page),
            (Key::Home, i64::MIN),
            (Key::End, i64::MAX),
        ];
        for (key, rows) in moves {
            if press(Modifiers::NONE, key) {
                self.scroll(rows);
            }
        }
        for (key, columns) in [(Key::ArrowLeft, -8), (Key::ArrowRight, 8)] {
            if press(Modifiers::NONE, key)
                && let Some(text) = &mut self.text
            {
                text.column = text.column.saturating_add_signed(columns);
            }
        }
    }

    fn set_mode(&mut self, mode: Mode) {
        // Without texts, there are only bytes.
        if self.mode.is_some() && (mode == Mode::Bytes || self.text.is_some()) {
            self.mode = Some(mode);
        }
    }

    fn heading(&mut self, ui: &mut Ui, _acts: &mut Vec<Act>) {
        let symbol = RichText::new(icon::GIT_DIFF).size(18.0);
        ui.label(symbol.color(palette(ui).accent_text));
        let title = RichText::new(t().compare_title).font(theme::semibold(14.0));
        ui.add(Label::new(title).truncate());
    }

    fn choices(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        for (mode, label) in [(Mode::Text, t().mode_text), (Mode::Bytes, t().mode_bytes)] {
            let is_possible = mode == Mode::Bytes || self.text.is_some();
            let is_chosen = self.mode == Some(mode);
            ui.add_enabled_ui(is_possible, |ui| {
                if ui.selectable_label(is_chosen, label).clicked() {
                    self.set_mode(mode);
                }
            });
        }
        ui.add_space(6.0);
        if self.mode == Some(Mode::Text) && self.text.is_some() {
            let mut options = self.options;
            ui.checkbox(&mut options.ignore_space, t().ignore_space);
            ui.checkbox(&mut options.ignore_case, t().ignore_case);
            if options != self.options
                && let Some(text) = &mut self.text
            {
                self.options = options;
                text.set_options(options);
            }
            ui.add_space(6.0);
        }
        if self.mode.is_some() {
            acts.extend(zoom::choose(ui).map(Act::ZoomTexts));
        }
    }

    fn buttons(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        if self.mode == Some(Mode::Text) {
            self.merging(ui);
        }
        self.arrows(ui);
        ui.add_space(6.0);
        if close_button(ui) {
            self.leave(acts);
        }
    }

    /// Buttons for what was copied from one file to the other.
    fn merging(&mut self, ui: &mut Ui) {
        let Some(text) = &mut self.text else { return };
        ui.menu_button(t().copy_all_differences, |ui| {
            for (to, label) in [
                (Side::Right, t().all_to_the_right),
                (Side::Left, t().all_to_the_left),
            ] {
                let button = Button::new(label);
                if ui.add_enabled(text.can_copy(to), button).clicked() {
                    text.copy(to, true);
                }
            }
        });
        let undo = ui.add_enabled_ui(text.can_undo(), |ui| {
            icon_button(ui, icon::ARROW_COUNTER_CLOCKWISE, t().undo, 28.0)
        });
        let redo = ui.add_enabled_ui(text.can_redo(), |ui| {
            icon_button(ui, icon::ARROW_CLOCKWISE, t().redo, 28.0)
        });
        if undo.inner.clicked() {
            text.undo();
        }
        if redo.inner.clicked() {
            text.redo();
        }
        ui.add_space(6.0);
    }

    /// From one difference to the next.
    fn arrows(&mut self, ui: &mut Ui) {
        let (at, count) = self.position();
        if count > 0 {
            let at = at.map_or("–".to_owned(), |at| (at + 1).to_string());
            let text = RichText::new(format!("{at} / {count}")).size(12.5);
            ui.label(text.color(palette(ui).dim));
        }
        let can_go_up = at.is_some_and(|at| at > 0);
        let can_go_down = at.map_or(count > 0, |at| at + 1 < count);
        let up = (icon::CARET_UP, t().previous_difference, Key::ArrowUp);
        let down = (icon::CARET_DOWN, t().next_difference, Key::ArrowDown);
        for (step, (symbol, label, key), is_possible) in
            [(-1, up, can_go_up), (1, down, can_go_down)]
        {
            ui.add_enabled_ui(is_possible, |ui| {
                let keys = egui::KeyboardShortcut::new(Modifiers::ALT, key);
                let hint = format!("{label}  ({})", ui.ctx().format_shortcut(&keys));
                let hint = |ui: &mut Ui| _ = ui.label(hint);
                let button = icon_button_with(ui, symbol, label, hint, 28.0, false);
                if button.clicked() {
                    self.go(step);
                }
            });
        }
    }

    /// Names of the files above their columns.
    fn titles(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let mut chosen = None;
        ui.columns(2, |columns| {
            for (ui, side) in columns.iter_mut().zip(Side::BOTH) {
                let layout = Layout::right_to_left(Align::Center);
                ui.with_layout(layout, |ui| {
                    // The editor would not know what was copied and is not saved.
                    let is_free = !self.has_changes() && !self.is_saving();
                    let edit = ui.add_enabled_ui(is_free, |ui| {
                        icon_button(ui, icon::PENCIL_SIMPLE, t().cmd_edit, 26.0)
                    });
                    if edit.inner.clicked() {
                        let File { place, entry } = self.files[side].clone();
                        acts.push(Act::OpenEditor(place, entry));
                    }
                    if self.saving[side].is_some() {
                        ui.spinner();
                    } else if self.is_changed(side) && primary_button(ui, t().save, false).clicked()
                    {
                        self.save(side, ui.ctx(), acts);
                    }
                    if self.mode == Some(Mode::Text)
                        && let Some(text) = &self.text
                    {
                        let mut encoding = text.document(side).encoding;
                        let combo = |ui: &mut Ui| {
                            ComboBox::from_id_salt(("encoding", side))
                                .selected_text(encoding.name())
                                .width(90.0)
                                .show_ui(ui, |ui| {
                                    for choice in ENCODINGS {
                                        ui.selectable_value(&mut encoding, *choice, choice.name());
                                    }
                                });
                        };
                        ui.add_enabled_ui(is_free, combo);
                        if encoding != text.document(side).encoding {
                            chosen = Some((side, encoding));
                        }
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        self.title(ui, side);
                    });
                });
            }
        });
        if let Some((side, encoding)) = chosen {
            self.encodings[side] = Some(encoding);
            self.load(ui.ctx());
        }
    }

    fn title(&self, ui: &mut Ui, side: Side) {
        let File { place, entry } = &self.files[side];
        let mut job = LayoutJob::default();
        let color = palette(ui).text;
        let format = TextFormat::simple(theme::semibold(13.0), color);
        job.append(&format::name(entry), 0.0, format);
        if self.is_changed(side) {
            let color = palette(ui).warning;
            let format = TextFormat::simple(FontId::proportional(12.5), color);
            job.append(&format!("• {}", t().changed_note), 10.0, format);
        }
        if let Some(folder) = place.path.parent() {
            let folder = format::location(&Location::new(place.fs.clone(), folder));
            let format = TextFormat::simple(FontId::proportional(12.0), palette(ui).dim);
            job.append(&folder, 10.0, format);
        }
        ui.add(Label::new(job).truncate())
            .on_hover_text(format::location(place));
    }

    fn status(&self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            let p = palette(ui);
            let (text, color) = match (self.mode, &self.text, &self.bytes) {
                _ if self.failure.is_some() => return,
                (Some(Mode::Text), Some(text), _) => text.summary(p),
                (Some(Mode::Bytes), _, Some(bytes)) => bytes.summary(p),
                _ => return,
            };
            ui.label(RichText::new(text).size(12.5).color(color));
            if let Some(text) = &self.text
                && self.mode == Some(Mode::Text)
                && text.is_unfinished()
                && ui
                    .small_button(t().stop_job)
                    .on_hover_text(t().compare_by_line)
                    .clicked()
            {
                text.hurry();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let sizes = Side::BOTH.map(|side| format::size(self.files[side].entry.size));
                let mut facts = vec![sizes.join(" | ")];
                if let (Some(Mode::Text), Some(text)) = (self.mode, &self.text) {
                    facts.insert(0, text.facts());
                }
                let text = RichText::new(facts.join("  ·  ")).size(12.0);
                ui.add(Label::new(text.color(p.dim)).truncate());
            });
        });
    }

    fn body(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        if let Some((side, error)) = &self.failure {
            let name = format::name(&self.files[*side].entry);
            ui.label(fill(t().cannot_open, &[&name]));
            return super::failure(ui, error, acts);
        }
        let wheel = zoom::wheel(ui, ui.available_rect_before_wrap());
        acts.extend(wheel.map(Act::ZoomTexts));
        match (self.mode, &mut self.text, &mut self.bytes) {
            (Some(Mode::Text), Some(text), _) => text.show(ui),
            (Some(Mode::Bytes), _, Some(bytes)) => bytes.show(ui, acts),
            _ => {
                ui.centered_and_justified(|ui| ui.spinner());
            }
        }
    }
}

/// Reads and compares two files, unless they are no texts.
fn read(
    files: &Pair<File>,
    encodings: Pair<Option<&'static Encoding>>,
    options: Options,
    context: &Context,
    wish: &Wish,
) -> Found {
    let mut contents = Pair::<Vec<u8>>::default();
    for side in Side::BOTH {
        let place = &files[side].place;
        let is_forced = encodings[side].is_some();
        // Bytes that are no text are known early.
        let is_wanted = |data: &[u8]| is_forced || !is_binary(data);
        let stop = || wish.is_gone();
        let result = place.fs.prepare(Need::Contents, wish.stop());
        let result = result
            .and_then(|()| place.read_until(0, &stop))
            .and_then(|file| content::read_start(file, TEXT_LIMIT, is_wanted));
        match result {
            Ok((data, true)) if is_forced || !is_binary(&data) => contents[side] = data,
            Ok(_) => return Ok(None),
            Err(error) if error.kind == ErrorKind::Cancelled => return Ok(None),
            Err(error) => return Err((side, error)),
        }
    }
    let is_same = contents.left == contents.right;
    let mut documents = Pair::of(|side| Document::read_as(&contents[side], encodings[side]));
    drop(contents);
    let contents = Pair::of(|side| std::mem::take(&mut documents[side].0.text));
    let colors = Pair::of(|side| {
        let name = format::name(&files[side].entry);
        Colors::new(context, &name, &contents[side])
    });
    let mut texts = Texts::uncompared(Pair::of(|side| to_lines(&contents[side])), options);
    drop(contents);
    let mut comparing = Comparing::start(context, &texts, options);
    let is_over = comparing.wait(&mut texts, wish);
    let mut view = TextView::new(documents, texts, colors, is_same, context);
    view.comparing = (!is_over).then_some(comparing);
    Ok(Some(view))
}

impl Page for ComparePage {
    fn places(&self) -> Vec<&Location> {
        let places = Side::BOTH.map(|side| &self.files[side].place);
        places.into_iter().collect()
    }

    fn show(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let context = ui.ctx().clone();
        self.poll(&context);
        self.poll_saving(acts);
        if !self.is_leaving {
            self.keys(ui, acts);
        }
        let frame = |vertical: i8| Frame::new().inner_margin(Margin::symmetric(14, vertical));
        let state = (self.mode, self.text.is_some());
        let header = Header {
            title: Self::heading,
            options: Self::choices,
            buttons: Self::buttons,
        };
        header.show(ui, "compare", state, self, acts);
        Panel::top("compare-titles")
            .exact_size(38.0)
            .frame(frame(4))
            .show_inside(ui, |ui| self.titles(ui, acts));
        Panel::bottom("compare-status")
            .exact_size(28.0)
            .frame(frame(2))
            .show_inside(ui, |ui| self.status(ui));
        CentralPanel::default()
            .frame(frame(6))
            .show_inside(ui, |ui| self.body(ui, acts));
        self.ask(&context, acts);
    }

    fn doing(&self) -> Doing {
        Doing::Comparing
    }

    fn is_idle(&self) -> bool {
        self.loading.is_none()
            && !self.is_saving()
            && self
                .text
                .as_ref()
                .is_none_or(|text| text.is_idle() && !text.is_coloring())
            && self.bytes.as_ref().is_none_or(ByteView::is_idle)
    }

    fn has_changes(&self) -> bool {
        Side::BOTH.into_iter().any(|side| self.is_changed(side))
    }

    fn want_to_leave(&mut self, acts: &mut Vec<Act>) {
        self.leave(acts);
    }

    fn changed(&mut self, place: &Location, context: &Context) {
        if let Some(at) = self.written.iter().position(|written| written == place) {
            self.written.remove(at);
            return;
        }
        if Side::BOTH
            .iter()
            .any(|&side| self.files[side].place == *place)
        {
            self.load(context);
        }
    }
}

/// Part of a line with another background.
struct Mark {
    range: Range<usize>,
    color: Color32,
}

/// Writes a part of one line. `column` is the first character that can be seen.
fn write(
    ui: &Ui,
    look: &Look,
    area: Rect,
    text: &str,
    marks: &[Mark],
    pieces: &[Piece],
    column: u64,
) {
    /// Longer lines are cut to what can be seen before they are drawn.
    const LONG: usize = 2000;
    let (mut range, mut before) = (0..text.len(), 0);
    if text.len() > LONG {
        let mut places = text.char_indices();
        for (at, character) in places.by_ref() {
            range.start = at;
            let width = content::width_of(character);
            if before + width > column {
                break;
            }
            before += width;
        }
        let visible = (area.width() / look.advance) as usize + 2;
        if let Some((end, _)) = places.nth(visible) {
            range.end = end;
        }
    }
    let (p, advance) = (palette(ui), look.advance);
    let mut job = LayoutJob::default();
    let mut add = |range: Range<usize>, background: Color32| {
        let text = &text[range.clone()];
        for (part, kind) in parts(text, range.start, pieces) {
            let text = text[part].replace('\t', "    ").replace('\r', "\\r");
            let color = kind.map_or(p.text, |kind| kind.color(p));
            let mut format = TextFormat::simple(look.font.clone(), color);
            format.background = background;
            job.append(&text, 0.0, format);
        }
    };
    let mut at = range.start;
    for mark in marks {
        let (start, end) = (mark.range.start.max(at), mark.range.end.min(range.end));
        if start < end {
            add(at..start, Color32::TRANSPARENT);
            add(start..end, mark.color);
            at = end;
        }
    }
    add(at..range.end, Color32::TRANSPARENT);
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let left = area.left() - (column as f32 - before as f32) * advance;
    let top = area.center().y - galley.size().y / 2.0;
    let painter = ui.painter_at(area);
    painter.galley(pos2(left, top), galley, p.text);
}
