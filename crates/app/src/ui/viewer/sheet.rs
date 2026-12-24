//! A file as text, bytes or picture.

use crate::{
    background::{Task, Wish},
    content::{self, Blocks, ENCODINGS, Row, Text},
    format,
    i18n::{fill, t},
    picture::{self, is_picture},
    syntax::Colors,
    theme::palette,
    ui::{
        colored::{parts, syntaxes},
        complaint, line,
        scroll::Scroll,
        text_width,
    },
    words::Words,
};
use egui::{
    Align, Color32, ColorImage, ComboBox, Context, FontId, Id, Label, Rect, ScrollArea, Sense,
    TextFormat, TextureHandle, TextureOptions, Ui, UiBuilder, WidgetInfo, WidgetType,
    text::LayoutJob, vec2,
};
use ferro_core::{Location, encoding::is_binary, seek::Wanted};
use ferro_vfs::{Entry, Need, Result, VfsError};
use std::{
    ops::Range,
    time::{Duration, Instant},
};

/// More than anybody reads. Bytes can be seen up to the end.
const TEXT_LIMIT: u64 = 32 << 20;
/// Bytes in a row.
const WIDTH: u64 = 16;
const PICTURE_LIMIT: u64 = 256 << 20;
const PICTURE_MEMORY: u64 = 1 << 30;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Text,
    Bytes,
    Picture,
}

/// Something that is fetched when it is first looked at.
enum Part<T> {
    Unknown,
    Loading(Task<T>),
    Ready(T),
    Failed(VfsError),
}

impl<T: Send + 'static> Part<T> {
    fn poll(&mut self) {
        if let Part::Loading(task) = self
            && let Some(result) = task.poll()
        {
            *self = match result {
                Ok(value) => Part::Ready(value),
                Err(error) => Part::Failed(error),
            };
        }
    }
}

struct Picture {
    image: ColorImage,
    /// Before it was made smaller to fit into the memory of the graphics card.
    size: [u32; 2],
}

/// One file with what was read of it so far.
pub struct Sheet {
    place: Location,
    entry: Entry,
    /// `None` until the start of the file is known.
    mode: Option<Mode>,
    /// Finds out what the file is. `None` means that it is no text.
    look: Option<Task<Option<Text>>>,
    text: Part<Text>,
    /// As soon as there is a text.
    colors: Option<Colors>,
    blocks: Blocks,
    picture: Part<Picture>,
    texture: Option<(TextureHandle, [u32; 2])>,
    /// Factor from pixels to points. `None` fits the picture into the window.
    zoom: Option<f32>,
    text_rows: Scroll,
    byte_rows: Scroll,
    /// The part of the text that was looked for.
    found: Option<Range<usize>>,
    found_bytes: Option<Range<u64>>,
    seeking: Option<Task<Option<Range<u64>>>>,
    /// Nothing is read before this, as the user may only pass by.
    start: Instant,
    /// Whether the user may be asked for something, such as a password.
    asks: bool,
}

fn get_ready(place: &Location, asks: bool, wish: &Wish) -> Result<()> {
    if asks {
        place.fs.prepare(Need::Contents, wish.stop())?;
    }
    Ok(())
}

impl Sheet {
    /// Waits for a moment before the file is read. If it does not have to wait, the user
    /// wants to see this file, and can be asked questions.
    pub fn new(place: Location, entry: Entry, wait: Duration) -> Self {
        Self {
            blocks: Blocks::new(place.clone()),
            mode: is_picture(&entry).then_some(Mode::Picture),
            place,
            entry,
            look: None,
            text: Part::Unknown,
            colors: None,
            picture: Part::Unknown,
            texture: None,
            zoom: None,
            text_rows: Scroll::default(),
            byte_rows: Scroll::default(),
            found: None,
            found_bytes: None,
            seeking: None,
            start: Instant::now() + wait,
            asks: wait.is_zero(),
        }
    }

    pub fn place(&self) -> &Location {
        &self.place
    }

    pub fn entry(&self) -> &Entry {
        &self.entry
    }

    /// The ways to look at the file, with their names.
    pub fn modes(&self) -> Vec<(Mode, &'static str)> {
        let mut modes = vec![(Mode::Text, t().mode_text), (Mode::Bytes, t().mode_bytes)];
        if is_picture(&self.entry) {
            modes.insert(0, (Mode::Picture, t().mode_picture));
        }
        modes
    }

    pub fn mode(&self) -> Option<Mode> {
        self.mode
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = Some(mode);
    }

    fn load_text(&mut self, ui: &Ui, encoding: Option<&'static encoding_rs::Encoding>) {
        let (place, asks) = (self.place.clone(), self.asks);
        self.text = Part::Loading(Task::start_with(ui.ctx(), move |wish| {
            get_ready(&place, asks, wish)?;
            let go_on = |_: &[u8]| !wish.is_gone();
            let (data, is_complete) = content::read_start(&place, TEXT_LIMIT, go_on)?;
            Ok(Text::new(data, is_complete, encoding))
        }));
    }

    /// Reads the file as text, but only its start if it is none.
    fn look(&self, ui: &Ui) -> Task<Option<Text>> {
        let (place, asks) = (self.place.clone(), self.asks);
        Task::start_with(ui.ctx(), move |wish| {
            get_ready(&place, asks, wish)?;
            let mut is_text = true;
            let go_on = |data: &[u8]| {
                is_text = !is_binary(data);
                is_text && !wish.is_gone()
            };
            let result = content::read_start(&place, TEXT_LIMIT, go_on);
            if !is_text {
                return Ok(None);
            }
            let (data, is_complete) = result?;
            Ok(Some(Text::new(data, is_complete, None)))
        })
    }

    pub fn load_picture(&mut self, ui: &Ui) {
        let (place, asks) = (self.place.clone(), self.asks);
        let largest = ui.input(|input| input.max_texture_side).min(8192) as u32;
        self.picture = Part::Loading(Task::start_with(ui.ctx(), move |wish| {
            get_ready(&place, asks, wish)?;
            let go_on = |_: &[u8]| !wish.is_gone();
            let (data, _) = content::read_start(&place, PICTURE_LIMIT, go_on)?;
            let picture = picture::decode(&data, largest, PICTURE_MEMORY);
            let picture = picture.map_err(|error| VfsError::other(error.to_string()))?;
            Ok(Picture {
                image: picture::to_egui(&picture.pixels),
                size: picture.size,
            })
        }));
    }

    pub fn is_loading(&self) -> bool {
        self.look.is_some()
            || matches!(self.text, Part::Loading(_))
            || matches!(self.picture, Part::Loading(_))
            || self.blocks.is_loading()
            || self.is_seeking()
            || Instant::now() < self.start
    }

    /// Whether the picture on the screen is going to change without the user.
    pub fn is_busy(&self) -> bool {
        self.is_loading() || self.colors.as_ref().is_some_and(Colors::is_busy)
    }

    pub fn has_picture(&self) -> bool {
        matches!(self.picture, Part::Ready(_))
    }

    pub fn poll(&mut self, ui: &Ui) {
        let wait = self.start.saturating_duration_since(Instant::now());
        if !wait.is_zero() {
            ui.ctx().request_repaint_after(wait);
            return;
        }
        self.text.poll();
        self.blocks.poll();
        self.picture.poll();
        if self.mode.is_some() {
            // The user did not wait for the answer.
            self.look = None;
        } else if let Some(look) = &self.look {
            if let Some(result) = look.poll() {
                self.look = None;
                self.mode = Some(match result {
                    Ok(None) => Mode::Bytes,
                    Ok(Some(text)) => {
                        self.text = Part::Ready(text);
                        Mode::Text
                    }
                    Err(error) => {
                        self.text = Part::Failed(error);
                        Mode::Text
                    }
                });
            }
        } else {
            self.look = Some(self.look(ui));
        }
        if let (Part::Ready(text), None) = (&self.text, &self.colors) {
            let name = format::name(&self.entry);
            self.colors = Some(Colors::new(ui.ctx(), &name, text.whole()));
        }
        match self.mode {
            Some(Mode::Text) if matches!(self.text, Part::Unknown) => self.load_text(ui, None),
            Some(Mode::Picture) if matches!(self.picture, Part::Unknown) => self.load_picture(ui),
            _ => {}
        }
    }

    pub fn scroll(&mut self, rows: i64) {
        let top = match self.mode {
            Some(Mode::Bytes) => &mut self.byte_rows.top,
            _ => &mut self.text_rows.top,
        };
        // The end is known where the rows are drawn.
        *top = top.saturating_add_signed(rows);
    }

    /// Goes to the next place with these words. Returns `None` if there is no text to look
    /// into.
    pub fn find(&mut self, words: &Words, backwards: bool) -> Option<bool> {
        let Part::Ready(text) = &self.text else {
            return None;
        };
        let from = match &self.found {
            Some(found) if backwards => found.start,
            Some(found) => found.end,
            None => {
                text.range(self.text_rows.top.min(text.rows.len() as u64 - 1) as usize)
                    .start
            }
        };
        self.found = words.find(text.whole(), from, backwards);
        self.reveal();
        Some(self.found.is_some())
    }

    fn reveal(&mut self) {
        if let (Part::Ready(text), Some(found)) = (&self.text, &self.found) {
            // Some lines above it help to understand it.
            self.text_rows.top = text.row_at(found.start).saturating_sub(4) as u64;
        }
    }

    /// Looks for bytes in the whole file, which can take a while.
    pub fn seek(&mut self, wanted: Wanted, backwards: bool, context: &Context) {
        let from = match &self.found_bytes {
            Some(found) if backwards => found.start,
            Some(found) => found.end,
            None => self.byte_rows.top * WIDTH,
        };
        let (place, size) = (self.place.clone(), self.entry.size);
        self.seeking = Some(Task::start_with(context, move |wish| {
            wanted.seek(&place, size, from, backwards, &|| wish.is_gone())
        }));
    }

    pub fn is_seeking(&self) -> bool {
        self.seeking.is_some()
    }

    /// Whether something was found, once, as soon as this is known.
    pub fn take_answer(&mut self) -> Option<Result<bool>> {
        let result = self.seeking.as_ref()?.poll()?;
        self.seeking = None;
        Some(result.map(|found| {
            let is_found = found.is_some();
            self.found_bytes = found;
            self.reveal_bytes();
            is_found
        }))
    }

    fn reveal_bytes(&mut self) {
        if let Some(found) = &self.found_bytes {
            self.byte_rows.top = (found.start / WIDTH).saturating_sub(4);
        }
    }

    /// Nobody waits for what is looked for anymore.
    pub fn stop_seeking(&mut self) {
        self.seeking = None;
    }

    /// Goes to a line of a text or to a position in a file. Returns whether it is one.
    pub fn go_to(&mut self, place: &str) -> bool {
        if self.mode == Some(Mode::Bytes) {
            let digits = place.strip_prefix("0x").unwrap_or(place);
            let Ok(position) = u64::from_str_radix(digits, 16) else {
                return false;
            };
            let position = position.min(self.entry.size.saturating_sub(1));
            self.found_bytes = Some(position..position + 1);
            self.reveal_bytes();
            return true;
        }
        let (Part::Ready(text), Ok(number)) = (&self.text, place.parse::<u32>()) else {
            return false;
        };
        let mut rows = text.rows.iter().enumerate().rev();
        let is_line = |row: &Row| row.number.is_some_and(|other| other <= number);
        let index = rows
            .find(|(_, row)| is_line(row))
            .map_or(0, |(index, _)| index);
        self.found = Some(text.range(index));
        self.reveal();
        true
    }

    /// Lets the user choose the encoding of a text.
    pub fn encodings(&mut self, ui: &mut Ui) {
        let Part::Ready(text) = &mut self.text else {
            return;
        };
        let mut encoding = text.encoding;
        ComboBox::from_id_salt("encoding")
            .selected_text(encoding.name())
            .show_ui(ui, |ui| {
                for choice in ENCODINGS {
                    ui.selectable_value(&mut encoding, *choice, choice.name());
                }
            });
        if encoding != text.encoding {
            let data = std::mem::take(&mut text.data);
            *text = Text::new(data, text.is_complete, Some(encoding));
            if let Some(colors) = &self.colors {
                colors.set_text(text.whole());
            }
            self.found = None;
        }
    }

    /// Lets the user choose the syntax of a text.
    pub fn syntaxes(&mut self, ui: &mut Ui) {
        if let Some(colors) = &self.colors {
            syntaxes(ui, "viewer-syntax", colors);
        }
    }

    pub fn sizes(&mut self, ui: &mut Ui) {
        if ui
            .selectable_label(self.zoom == Some(1.0), "100 %")
            .clicked()
        {
            self.zoom = Some(1.0);
        }
        if ui.selectable_label(self.zoom.is_none(), t().fit).clicked() {
            self.zoom = None;
        }
    }

    /// What there is to say about the file.
    pub fn facts(&self) -> Vec<String> {
        let mut facts = vec![format::size(self.entry.size)];
        match (self.mode, &self.text, &self.picture) {
            (Some(Mode::Text), Part::Ready(text), _) => {
                let lines = text.rows.iter().filter_map(|row| row.number).next_back();
                facts.push(fill(t().lines, &[&lines.unwrap_or(0)]));
                if !text.is_complete {
                    facts.push(fill(t().only_start, &[&(TEXT_LIMIT >> 20)]));
                }
            }
            (Some(Mode::Picture), _, Part::Ready(picture)) => {
                facts.push(format!("{} × {}", picture.size[0], picture.size[1]));
            }
            _ => {}
        }
        facts
    }

    pub fn body(&mut self, ui: &mut Ui, wrap: bool) {
        let failure = match (self.mode, &self.text, &self.picture) {
            (Some(Mode::Text), Part::Failed(error), _) => Some(error),
            (Some(Mode::Picture), _, Part::Failed(error)) => Some(error),
            (Some(Mode::Bytes), ..) => self.blocks.error.as_ref(),
            _ => None,
        };
        if let Some(error) = failure {
            return complaint(ui, &format::error(error));
        }
        match self.mode {
            Some(Mode::Text) => self.show_text(ui, wrap),
            Some(Mode::Bytes) => self.show_bytes(ui),
            Some(Mode::Picture) => self.show_picture(ui),
            None => {
                ui.centered_and_justified(|ui| ui.spinner());
            }
        }
    }

    fn show_text(&mut self, ui: &mut Ui, wrap: bool) {
        let Part::Ready(text) = &self.text else {
            ui.centered_and_justified(|ui| ui.spinner());
            return;
        };
        const HEIGHT: f32 = 18.0;
        let count = text.rows.len() as u64;
        let p = palette(ui);
        let font = FontId::monospace(13.0);
        let gutter = 9.0 * (count.to_string().len() as f32) + 14.0;
        let room = ui.available_size() - vec2(gutter + 16.0, 0.0);
        let visible = (room.y / HEIGHT).floor().max(1.0) as usize;
        let last = if wrap {
            let advance = text_width(ui, "0", font.clone());
            last_top(text, visible, (room.x / advance) as usize)
        } else {
            text.rows.len().saturating_sub(visible)
        };
        let area = self.text_rows.show(ui, last as u64, HEIGHT);
        let mut ui = ui.new_child(UiBuilder::new().max_rect(area));
        ui.set_clip_rect(area);
        let mut top = area.top();
        let found = self.found.clone();
        let found_row = found.as_ref().map(|found| text.row_at(found.start));
        let mut look = self.colors.as_ref().map(Colors::look);
        let mut draw = |ui: &mut Ui, wrap: bool| {
            for index in self.text_rows.top..count {
                if top > area.bottom() {
                    break;
                }
                let index = index as usize;
                let row = text.row(index);
                let (line_index, offset) = text.place(index);
                let pieces = look.as_mut().map_or(&[][..], |look| look.line(line_index));
                let mut job = LayoutJob::default();
                let start = text.range(index).start;
                for (range, kind) in parts(row, offset, pieces) {
                    let color = kind.map_or(p.text, |kind| kind.color(p));
                    for (range, is_found) in split(range, start, found.as_ref()) {
                        let mut format = TextFormat::simple(font.clone(), color);
                        if is_found {
                            format.background = p.accent.gamma_multiply(0.45);
                        }
                        job.append(&row[range].replace('\t', "    "), 0.0, format);
                    }
                }
                let left = area.left() + gutter;
                let place = Rect::from_min_max(egui::pos2(left, top), area.right_bottom());
                let mut row_ui = ui.new_child(UiBuilder::new().max_rect(place).id_salt(index));
                let background = ui.painter().add(egui::Shape::Noop);
                let label = Label::new(job).selectable(true);
                let label = if wrap { label.wrap() } else { label.extend() };
                let response = row_ui.add(label);
                let height = response.rect.height().max(HEIGHT);
                let whole = Rect::from_x_y_ranges(area.x_range(), top..=top + height);
                if found_row == Some(index) {
                    let shape = egui::Shape::rect_filled(whole, 3.0, p.accent_fill());
                    ui.painter().set(background, shape);
                }
                if let Some(number) = text.rows[index].number {
                    let place = Rect::from_min_size(whole.min, vec2(gutter - 12.0, HEIGHT));
                    let font = FontId::monospace(11.5);
                    line(ui, place, &number.to_string(), font, p.faint, Align::Max);
                }
                top += height;
            }
        };
        if wrap {
            draw(&mut ui, true);
        } else {
            ScrollArea::horizontal()
                .auto_shrink(false)
                .show(&mut ui, |ui| {
                    let width = ui
                        .data(|data| data.get_temp::<f32>(Id::new("viewer-width")))
                        .unwrap_or(area.width());
                    ui.set_width(width);
                    draw(ui, false);
                    let widest = (self.text_rows.top..count.min(self.text_rows.top + 100))
                        .map(|index| text.row(index as usize).chars().count())
                        .max();
                    let width = widest.unwrap_or(0) as f32 * 8.0 + gutter + 20.0;
                    let width = width.max(area.width());
                    ui.data_mut(|data| data.insert_temp(Id::new("viewer-width"), width));
                });
        }
    }

    fn show_bytes(&mut self, ui: &mut Ui) {
        const HEIGHT: f32 = 18.0;
        let count = self.entry.size.div_ceil(WIDTH);
        let visible = (ui.available_height() / HEIGHT).ceil() as u64;
        let last = (count + 1).saturating_sub(visible);
        let area = self.byte_rows.show(ui, last, HEIGHT);
        let p = palette(ui);
        let offset = self.byte_rows.top * WIDTH;
        let left = self.entry.size.saturating_sub(offset).min(visible * WIDTH);
        let Some(data) = self.blocks.get(offset, left as usize, ui.ctx()) else {
            ui.put(area, egui::Spinner::new());
            return;
        };
        let font = FontId::monospace(13.0);
        let found = self.found_bytes.clone();
        let painter = ui.painter_at(area);
        let digits = format!("{:x}", self.entry.size).len().max(8);
        let advance = text_width(ui, "0", font.clone());
        for (index, row) in data.chunks(WIDTH as usize).enumerate() {
            let top = area.top() + HEIGHT * index as f32;
            let write = |column: usize, text: String, color: Color32| {
                let place = egui::pos2(area.left() + advance * column as f32, top);
                painter.text(place, egui::Align2::LEFT_TOP, text, font.clone(), color);
            };
            let start = offset + index as u64 * WIDTH;
            let is_found = |at: &u64| found.as_ref().is_some_and(|found| found.contains(at));
            for at in (start..start + row.len() as u64).filter(is_found) {
                let column = (at - start) as usize;
                let mark = |column: usize, width: f32| {
                    let left = area.left() + advance * column as f32;
                    let size = vec2(advance * width, HEIGHT);
                    let place = Rect::from_min_size(egui::pos2(left, top - 1.0), size);
                    painter.rect_filled(place, 0.0, p.accent.gamma_multiply(0.45));
                };
                mark(digits + 2 + column * 3 + column / 8, 2.0);
                mark(digits + 2 + 51 + column, 1.0);
            }
            write(0, format!("{start:0digits$x}"), p.faint);
            for (half, bytes) in row.chunks(8).enumerate() {
                let bytes: Vec<_> = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
                write(digits + 2 + half * 25, bytes.join(" "), p.text);
            }
            let printable = |&byte: &u8| {
                if (0x20..0x7f).contains(&byte) {
                    byte as char
                } else {
                    '·'
                }
            };
            let text: String = row.iter().map(printable).collect();
            write(digits + 2 + 51, text, p.accent_text);
        }
    }

    fn show_picture(&mut self, ui: &mut Ui) {
        let Part::Ready(picture) = &mut self.picture else {
            ui.centered_and_justified(|ui| ui.spinner());
            return;
        };
        let (texture, size) = self.texture.get_or_insert_with(|| {
            let image = std::mem::take(&mut picture.image);
            let options = TextureOptions::LINEAR;
            (
                ui.ctx().load_texture("picture", image, options),
                picture.size,
            )
        });
        let area = ui.available_rect_before_wrap();
        let natural = vec2(size[0] as f32, size[1] as f32) / ui.ctx().pixels_per_point();
        let fitting = (area.width() / natural.x)
            .min(area.height() / natural.y)
            .min(1.0);
        if ui.rect_contains_pointer(area) {
            let turned = ui.input(|input| input.smooth_scroll_delta().y);
            if turned != 0.0 {
                let zoom = self.zoom.unwrap_or(fitting) * (turned / 200.0).exp();
                self.zoom = Some(zoom.clamp(0.02, 32.0));
            }
        }
        let shown = natural * self.zoom.unwrap_or(fitting);
        let source = egui::scroll_area::ScrollSource {
            mouse_wheel: false,
            ..Default::default()
        };
        ScrollArea::both()
            .auto_shrink(false)
            .scroll_source(source)
            .show(ui, |ui| {
                let space = shown.max(ui.available_size());
                let (place, response) = ui.allocate_exact_size(space, Sense::hover());
                let place = Rect::from_center_size(place.center(), shown);
                let whole = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                ui.painter()
                    .image(texture.id(), place, whole, Color32::WHITE);
                response.widget_info(|| {
                    WidgetInfo::labeled(WidgetType::Image, true, format::name(&self.entry))
                });
            });
    }
}

/// The row at the top when the end of a text is on the screen, if rows are
/// broken after `width` characters.
/// Cuts a part of a row, which begins at `start` in the text, where `found` begins and ends.
fn split(
    part: Range<usize>,
    start: usize,
    found: Option<&Range<usize>>,
) -> impl Iterator<Item = (Range<usize>, bool)> {
    let found = found.cloned().unwrap_or_default();
    let place = |at: usize| at.saturating_sub(start).clamp(part.start, part.end);
    let (from, to) = (place(found.start), place(found.end));
    let parts = [
        (part.start..from, false),
        (from..to, true),
        (to..part.end, false),
    ];
    parts.into_iter().filter(|(part, _)| part.start < part.end)
}

fn last_top(text: &Text, visible: usize, width: usize) -> usize {
    let mut used = 0;
    for index in (0..text.rows.len()).rev() {
        // Characters outside ASCII can be twice as wide.
        let row = text.row(index);
        let length = row.chars().map(|c| if c.is_ascii() { 1 } else { 2 });
        used += length.sum::<usize>().div_ceil(width.max(1)).max(1);
        if used > visible {
            return (index + 1).min(text.rows.len() - 1);
        }
    }
    0
}
