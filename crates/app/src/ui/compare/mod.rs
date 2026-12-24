//! Shows two files side by side, and how they differ.

mod bytes;
mod text;

use self::{bytes::ByteView, text::TextView};
use super::{Page, bars::close_button, complaint, icon_button, scroll::Scroll};
use crate::{
    app::Act,
    background::{Task, Wish},
    content::{self, Document, ENCODINGS},
    format,
    i18n::{fill, t},
    theme::{self, palette},
};
use egui::{
    Align, CentralPanel, Color32, ComboBox, Context, FontId, Frame, Key, Label, Layout, Margin,
    Modifiers, Panel, Rect, RichText, TextFormat, Ui, pos2, text::LayoutJob,
};
use egui_phosphor::regular as icon;
use encoding_rs::Encoding;
use ferro_core::{
    Location,
    diff::{Options, Texts, to_lines},
    encoding::is_binary,
    sync::{Pair, Side},
};
use ferro_vfs::{Entry, ErrorKind, Need, VfsError};
use std::ops::Range;

/// Larger files are compared byte by byte only.
const TEXT_LIMIT: u64 = 32 << 20;
/// Height of a row.
const HEIGHT: f32 = 18.0;

#[derive(Debug, Clone)]
pub struct File {
    pub place: Location,
    pub entry: Entry,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Text,
    Bytes,
}

/// A file that could not be read.
type Failure = (Side, VfsError);
/// Nothing if the files are no texts.
type Found = Result<Option<TextView>, Failure>;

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
        };
        page.load(context);
        page
    }

    fn load(&mut self, context: &Context) {
        let (files, options) = (self.files.clone(), self.options);
        let encodings = self.encodings;
        let load = move |wish: &Wish| Ok(read(&files, encodings, options, wish));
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
        let press = |modifiers: Modifiers, key: Key| {
            ui.input_mut(|input| input.consume_key(modifiers, key))
        };
        for (key, step) in [(Key::ArrowUp, -1), (Key::ArrowDown, 1)] {
            if press(Modifiers::ALT, key) {
                self.go(step);
            }
        }
        if press(Modifiers::NONE, Key::Escape) || press(Modifiers::NONE, Key::F10) {
            acts.push(Act::ClosePage);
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

    fn header(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        ui.horizontal_centered(|ui| {
            let p = palette(ui);
            let symbol = RichText::new(icon::GIT_DIFF).size(18.0);
            ui.label(symbol.color(p.accent_text));
            ui.label(RichText::new(t().compare_title).font(theme::semibold(14.0)));
            ui.add_space(10.0);
            for (mode, label) in [(Mode::Text, t().mode_text), (Mode::Bytes, t().mode_bytes)] {
                let is_possible = mode == Mode::Bytes || self.text.is_some();
                let is_chosen = self.mode == Some(mode);
                ui.add_enabled_ui(is_possible, |ui| {
                    if ui.selectable_label(is_chosen, label).clicked() {
                        self.set_mode(mode);
                    }
                });
            }
            if self.mode == Some(Mode::Text) && self.text.is_some() {
                ui.add_space(10.0);
                let mut options = self.options;
                ui.checkbox(&mut options.ignore_space, t().ignore_space);
                ui.checkbox(&mut options.ignore_case, t().ignore_case);
                if options != self.options
                    && let Some(text) = &mut self.text
                {
                    self.options = options;
                    text.set_options(options, ui.ctx());
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if close_button(ui) {
                    acts.push(Act::ClosePage);
                }
                ui.add_space(8.0);
                self.arrows(ui);
            });
        });
    }

    /// From one difference to the next.
    fn arrows(&mut self, ui: &mut Ui) {
        let (at, count) = self.position();
        let is_possible = [
            at.map_or(count > 0, |at| at + 1 < count),
            at.is_some_and(|at| at > 0),
        ];
        let buttons = [
            (1, icon::CARET_DOWN, t().next_difference, Key::ArrowDown),
            (-1, icon::CARET_UP, t().previous_difference, Key::ArrowUp),
        ];
        for ((step, symbol, label, key), is_possible) in buttons.into_iter().zip(is_possible) {
            ui.add_enabled_ui(is_possible, |ui| {
                let keys = egui::KeyboardShortcut::new(Modifiers::ALT, key);
                let hint = ui.ctx().format_shortcut(&keys);
                let button = icon_button(ui, symbol, label, 28.0).on_hover_text(hint);
                if button.clicked() {
                    self.go(step);
                }
            });
        }
        if count > 0 {
            let at = at.map_or("–".to_owned(), |at| (at + 1).to_string());
            let text = RichText::new(format!("{at} / {count}")).size(12.5);
            ui.label(text.color(palette(ui).dim));
        }
    }

    /// Names of the files above their columns.
    fn titles(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let mut chosen = None;
        ui.columns(2, |columns| {
            for (ui, side) in columns.iter_mut().zip(Side::BOTH) {
                let layout = Layout::right_to_left(Align::Center);
                ui.with_layout(layout, |ui| {
                    if icon_button(ui, icon::PENCIL_SIMPLE, t().cmd_edit, 26.0).clicked() {
                        let File { place, entry } = self.files[side].clone();
                        acts.push(Act::OpenEditor(place, entry));
                    }
                    if self.mode == Some(Mode::Text)
                        && let Some(text) = &self.text
                    {
                        let mut encoding = text.document(side).encoding;
                        ComboBox::from_id_salt(("encoding", side))
                            .selected_text(encoding.name())
                            .width(90.0)
                            .show_ui(ui, |ui| {
                                for choice in ENCODINGS {
                                    ui.selectable_value(&mut encoding, *choice, choice.name());
                                }
                            });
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

    fn body(&mut self, ui: &mut Ui) {
        if let Some((side, error)) = &self.failure {
            let name = format::name(&self.files[*side].entry);
            let text = format!(
                "{}: {}",
                fill(t().cannot_open, &[&name]),
                format::error(error)
            );
            return complaint(ui, &text);
        }
        match (self.mode, &mut self.text, &mut self.bytes) {
            (Some(Mode::Text), Some(text), _) => text.show(ui),
            (Some(Mode::Bytes), _, Some(bytes)) => bytes.show(ui),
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
    wish: &Wish,
) -> Found {
    let mut contents = Pair::<Vec<u8>>::default();
    for side in Side::BOTH {
        let place = &files[side].place;
        let is_forced = encodings[side].is_some();
        // Bytes that are no text are known early.
        let go_on = |data: &[u8]| !wish.is_gone() && (is_forced || !is_binary(data));
        let result = place.fs.prepare(Need::Contents, wish.stop());
        let result = result.and_then(|()| content::read_start(place, TEXT_LIMIT, go_on));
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
    let lines = Pair::of(|side| to_lines(&std::mem::take(&mut documents[side].0.text)));
    let texts = Texts::new(lines, options);
    Ok(Some(TextView::new(documents, texts, is_same)))
}

impl Page for ComparePage {
    fn show(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        self.poll(&ui.ctx().clone());
        self.keys(ui, acts);
        let frame = |vertical: i8| Frame::new().inner_margin(Margin::symmetric(14, vertical));
        Panel::top("compare-header")
            .exact_size(44.0)
            .frame(frame(4))
            .show_inside(ui, |ui| self.header(ui, acts));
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
            .show_inside(ui, |ui| self.body(ui));
    }

    fn is_idle(&self) -> bool {
        self.loading.is_none()
            && self.text.as_ref().is_none_or(TextView::is_idle)
            && self.bytes.as_ref().is_none_or(ByteView::is_idle)
    }

    fn changed(&mut self, place: &Location, context: &Context) {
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

/// Writes a part of one line. `column` is the first character that can be seen, and
/// `advance` the width of a character.
fn write(ui: &Ui, area: Rect, text: &str, marks: &[Mark], column: u64, advance: f32) {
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
        let visible = (area.width() / advance) as usize + 2;
        if let Some((end, _)) = places.nth(visible) {
            range.end = end;
        }
    }
    let p = palette(ui);
    let mut job = LayoutJob::default();
    let mut add = |range: Range<usize>, background: Color32| {
        if range.start < range.end {
            let text = text[range].replace('\t', "    ").replace('\r', "\\r");
            let mut format = TextFormat::simple(FontId::monospace(13.0), p.text);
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
