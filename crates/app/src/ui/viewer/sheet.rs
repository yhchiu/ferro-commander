//! A file as text, bytes or picture.

use super::{
    long::Long,
    rows::{Drawn, Frame, HEIGHT, add, draw},
};
use crate::{
    background::{Task, Wish},
    content::{self, BLOCK, Blocks, ENCODINGS, Row, Text},
    format,
    i18n::{fill, t},
    long_text::LongText,
    picture::{
        self, is_picture,
        svg::{Drawing, is_vector},
    },
    syntax::Colors,
    theme::palette,
    ui::{
        colored::{parts, syntaxes},
        complaint,
        scroll::Scroll,
        text_width,
    },
    words::Words,
};
use egui::{
    Color32, ColorImage, ComboBox, Context, FontId, Mesh, Rect, ScrollArea, Sense, TextureHandle,
    TextureOptions, Ui, Vec2, WidgetInfo, WidgetType, text::LayoutJob, vec2,
};
use ferro_core::{Location, encoding::is_binary, seek::Wanted};
use ferro_vfs::{Entry, Need, Result, VfsError};
use image::ImageError;
use std::{
    ops::Range,
    sync::Arc,
    time::{Duration, Instant},
};

/// Larger texts are not kept in memory as a whole.
const TEXT_LIMIT: u64 = 32 << 20;
/// Bytes in a row.
const WIDTH: u64 = 16;
const PICTURE_LIMIT: u64 = 256 << 20;
const PICTURE_MEMORY: u64 = 1 << 30;
/// Drawings become blurred if they are shown larger than this.
const DRAWING: u32 = 4096;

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

/// A text on the screen.
enum Reading {
    Short(Text),
    Long(Box<Long>),
}

struct Picture {
    contents: Contents,
    /// Before it was made smaller to fit into the memory of the graphics card.
    size: [f32; 2],
}

enum Contents {
    /// Until the graphics card has them.
    Pixels(ColorImage),
    /// Is drawn as large as it is shown.
    Drawing(Arc<Drawing>),
}

/// What is on the screen of a picture.
struct Shown {
    texture: TextureHandle,
    is_transparent: bool,
}

impl Shown {
    fn new(context: &Context, image: ColorImage) -> Self {
        Self {
            is_transparent: image.pixels.iter().any(|pixel| !pixel.is_opaque()),
            texture: context.load_texture("picture", image, TextureOptions::LINEAR),
        }
    }
}

/// One file with what was read of it so far.
pub struct Sheet {
    place: Location,
    entry: Entry,
    /// `None` until the start of the file is known.
    mode: Option<Mode>,
    /// Finds out what the file is. `None` means that it is no text.
    look: Option<Task<Option<Reading>>>,
    text: Part<Reading>,
    /// As soon as there is a text. Long ones have none.
    colors: Option<Colors>,
    blocks: Blocks,
    picture: Part<Picture>,
    shown: Option<Shown>,
    /// The longer side of the drawing in pixels, and the task that makes it.
    drawn: u32,
    drawing: Option<Task<ColorImage>>,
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

fn read_long(place: &Location, size: u64, start: &[u8]) -> Reading {
    let text = LongText::new(place.clone(), size, start, None);
    Reading::Long(Box::new(Long::new(place.clone(), text)))
}

fn broken(error: ImageError) -> VfsError {
    VfsError::other(error.to_string())
}

fn largest_texture(ui: &Ui) -> u32 {
    ui.input(|input| input.max_texture_side) as u32
}

/// What is seen through a transparent picture. Neither black nor white disappears on it.
fn squares(ui: &Ui, place: Rect) {
    const SIDE: f32 = 12.0;
    let seen = place.intersect(ui.clip_rect());
    let mut mesh = Mesh::default();
    mesh.add_colored_rect(seen, Color32::from_gray(0xc8));
    let index = |at: f32| (at / SIDE).floor() as i32;
    let (from, to) = (seen.min - place.min, seen.max - place.min);
    for row in index(from.y)..=index(to.y) {
        for column in index(from.x)..=index(to.x) {
            if (row + column) % 2 == 0 {
                let corner = place.min + vec2(column as f32, row as f32) * SIDE;
                let square = Rect::from_min_size(corner, Vec2::splat(SIDE)).intersect(seen);
                mesh.add_colored_rect(square, Color32::from_gray(0xb0));
            }
        }
    }
    ui.painter().add(mesh);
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
            shown: None,
            drawn: 0,
            drawing: None,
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

    fn load_text(&mut self, ui: &Ui) {
        let (place, asks, size) = (self.place.clone(), self.asks, self.entry.size);
        self.text = Part::Loading(Task::start_with(ui.ctx(), move |wish| {
            get_ready(&place, asks, wish)?;
            let go_on = |_: &[u8]| !wish.is_gone();
            if size > TEXT_LIMIT {
                let (data, _) = content::read_start(&place, BLOCK, go_on)?;
                return Ok(read_long(&place, size, &data));
            }
            let (data, is_complete) = content::read_start(&place, TEXT_LIMIT, go_on)?;
            Ok(Reading::Short(Text::new(data, is_complete, None)))
        }));
    }

    /// Reads the file as text, but only its start if it is none.
    fn look(&self, ui: &Ui) -> Task<Option<Reading>> {
        let (place, asks, size) = (self.place.clone(), self.asks, self.entry.size);
        Task::start_with(ui.ctx(), move |wish| {
            get_ready(&place, asks, wish)?;
            if size > TEXT_LIMIT {
                let go_on = |_: &[u8]| !wish.is_gone();
                let (data, _) = content::read_start(&place, BLOCK, go_on)?;
                return Ok((!is_binary(&data)).then(|| read_long(&place, size, &data)));
            }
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
            Ok(Some(Reading::Short(Text::new(data, is_complete, None))))
        })
    }

    pub fn load_picture(&mut self, ui: &Ui) {
        let (place, asks) = (self.place.clone(), self.asks);
        let largest = largest_texture(ui).min(8192);
        self.picture = Part::Loading(Task::start_with(ui.ctx(), move |wish| {
            get_ready(&place, asks, wish)?;
            let go_on = |_: &[u8]| !wish.is_gone();
            let (data, _) = content::read_start(&place, PICTURE_LIMIT, go_on)?;
            if is_vector(&data) {
                let drawing = Drawing::read(&data).map_err(broken)?;
                return Ok(Picture {
                    size: drawing.size(),
                    contents: Contents::Drawing(drawing.into()),
                });
            }
            let picture = picture::decode(&data, largest, PICTURE_MEMORY).map_err(broken)?;
            Ok(Picture {
                contents: Contents::Pixels(picture::to_egui(&picture.pixels)),
                size: picture.size.map(|side| side as f32),
            })
        }));
    }

    pub fn is_loading(&self) -> bool {
        self.look.is_some()
            || matches!(self.text, Part::Loading(_))
            || matches!(self.picture, Part::Loading(_))
            || self.drawing.is_some()
            || self.blocks.is_loading()
            || self.long().is_some_and(Long::is_loading)
            || self.is_seeking()
            || Instant::now() < self.start
    }

    /// Whether the picture on the screen is going to change without the user.
    pub fn is_busy(&self) -> bool {
        self.is_loading()
            || self.long().is_some_and(Long::is_counting)
            || self.colors.as_ref().is_some_and(Colors::is_busy)
    }

    fn long(&self) -> Option<&Long> {
        match &self.text {
            Part::Ready(Reading::Long(long)) => Some(long),
            _ => None,
        }
    }

    fn long_mut(&mut self) -> Option<&mut Long> {
        match &mut self.text {
            Part::Ready(Reading::Long(long)) => Some(long),
            _ => None,
        }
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
        if let Some(result) = self.drawing.as_ref().and_then(Task::poll) {
            self.drawing = None;
            match result {
                Ok(image) => self.shown = Some(Shown::new(ui.ctx(), image)),
                // The one that is there has fewer pixels, but it is a picture.
                Err(_) if self.shown.is_some() => {}
                Err(error) => self.picture = Part::Failed(error),
            }
        }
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
        // Reading a large file from far away takes too long to do it unasked.
        let is_near = self.place.fs.native_path(&self.place.path).is_some();
        if let Some(long) = self.long_mut() {
            long.poll(ui.ctx());
            if is_near {
                long.count(ui.ctx());
            }
        }
        if let (Part::Ready(Reading::Short(text)), None) = (&self.text, &self.colors) {
            let name = format::name(&self.entry);
            self.colors = Some(Colors::new(ui.ctx(), &name, text.whole()));
        }
        match self.mode {
            Some(Mode::Text) if matches!(self.text, Part::Unknown) => self.load_text(ui),
            Some(Mode::Picture) if matches!(self.picture, Part::Unknown) => self.load_picture(ui),
            _ => {}
        }
    }

    pub fn scroll(&mut self, rows: i64) {
        if self.mode == Some(Mode::Text)
            && let Some(long) = self.long_mut()
        {
            return long.scroll(rows);
        }
        let top = match self.mode {
            Some(Mode::Bytes) => &mut self.byte_rows.top,
            _ => &mut self.text_rows.top,
        };
        // The end is known where the rows are drawn.
        *top = top.saturating_add_signed(rows);
    }

    /// Goes to the next place with these words. Returns `None` if there is no text to look
    /// into, or if it takes a while.
    pub fn find(&mut self, words: Words, backwards: bool, context: &Context) -> Option<bool> {
        let text = match &mut self.text {
            Part::Ready(Reading::Short(text)) => text,
            Part::Ready(Reading::Long(long)) => {
                long.seek(words, backwards, context);
                return None;
            }
            _ => return None,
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
        if let (Part::Ready(Reading::Short(text)), Some(found)) = (&self.text, &self.found) {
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
        self.seeking.is_some() || self.long().is_some_and(Long::is_seeking)
    }

    /// Whether something was found, once, as soon as this is known.
    pub fn take_answer(&mut self) -> Option<Result<bool>> {
        let Some(seeking) = &self.seeking else {
            return self.long_mut()?.take_answer();
        };
        let result = seeking.poll()?;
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
        if let Some(long) = self.long_mut() {
            long.stop_seeking();
        }
    }

    /// Goes to a line of a text or to a position in a file. Returns whether it is one.
    pub fn go_to(&mut self, place: &str, context: &Context) -> bool {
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
        let Ok(number) = place.parse::<u32>() else {
            return false;
        };
        let text = match &mut self.text {
            Part::Ready(Reading::Short(text)) => text,
            Part::Ready(Reading::Long(long)) => {
                long.go_to(number.into(), context);
                return true;
            }
            _ => return false,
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
        let known = match &self.text {
            Part::Ready(Reading::Short(text)) => text.encoding,
            Part::Ready(Reading::Long(long)) => long.encoding(),
            _ => return,
        };
        let mut encoding = known;
        ComboBox::from_id_salt("encoding")
            .selected_text(encoding.name())
            .show_ui(ui, |ui| {
                for choice in ENCODINGS {
                    ui.selectable_value(&mut encoding, *choice, choice.name());
                }
            });
        if encoding == known {
            return;
        }
        match &mut self.text {
            Part::Ready(Reading::Short(text)) => {
                let data = std::mem::take(&mut text.data);
                *text = Text::new(data, text.is_complete, Some(encoding));
                if let Some(colors) = &self.colors {
                    colors.set_text(text.whole());
                }
                self.found = None;
            }
            Part::Ready(Reading::Long(long)) => long.set_encoding(encoding, ui.ctx()),
            _ => {}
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
            (Some(Mode::Text), Part::Ready(Reading::Long(long)), _) => facts.extend(long.facts()),
            (Some(Mode::Text), Part::Ready(Reading::Short(text)), _) => {
                let lines = text.rows.iter().filter_map(|row| row.number).next_back();
                facts.push(fill(t().lines, &[&lines.unwrap_or(0)]));
                if !text.is_complete {
                    facts.push(fill(t().only_start, &[&(TEXT_LIMIT >> 20)]));
                }
            }
            (Some(Mode::Picture), _, Part::Ready(picture)) => {
                let [width, height] = picture.size.map(f32::round);
                facts.push(format!("{width} × {height}"));
            }
            _ => {}
        }
        facts
    }

    pub fn body(&mut self, ui: &mut Ui, wrap: bool) {
        let failure = match (self.mode, &self.text, &self.picture) {
            (Some(Mode::Text), Part::Failed(error), _) => Some(error),
            (Some(Mode::Text), Part::Ready(Reading::Long(long)), _) => long.error(),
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
        let text = match &mut self.text {
            Part::Ready(Reading::Long(long)) => return long.show(ui, wrap),
            Part::Ready(Reading::Short(text)) => text,
            _ => {
                ui.centered_and_justified(|ui| ui.spinner());
                return;
            }
        };
        let count = text.rows.len();
        let frame = Frame::new(ui, count.to_string().len(), wrap);
        let texts = (0..count).rev().map(|index| text.row(index));
        let last = frame.last_top(texts, count);
        let area = self.text_rows.show(ui, last as u64, HEIGHT);
        let top = self.text_rows.top as usize;
        let near = top..count.min(top + 100);
        let widest = near.map(|index| text.row(index).chars().count()).max();
        let p = palette(ui);
        let mark = p.accent.gamma_multiply(0.45);
        let found = self.found.as_ref();
        let found_row = found.map(|found| text.row_at(found.start));
        let mut look = self.colors.as_ref().map(Colors::look);
        let rows = (top..count).map(|index| {
            let row = text.row(index);
            let (line_index, offset) = text.place(index);
            let pieces = look.as_mut().map_or(&[][..], |look| look.line(line_index));
            let start = text.range(index).start;
            let found = found
                .map(|found| found.start.saturating_sub(start)..found.end.saturating_sub(start));
            let mut job = LayoutJob::default();
            for (range, kind) in parts(row, offset, pieces) {
                let color = kind.map_or(p.text, |kind| kind.color(p));
                add(&mut job, row, range, found.as_ref(), color, mark);
            }
            Drawn {
                id: index as u64,
                job,
                number: text.rows[index].number.map(u64::from),
                is_marked: found_row == Some(index),
            }
        });
        draw(ui, area, &frame, widest.unwrap_or(0), rows);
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
        let area = ui.available_rect_before_wrap();
        let points = ui.ctx().pixels_per_point();
        let natural = Vec2::from(picture.size) / points;
        let mut fitting = (area.width() / natural.x).min(area.height() / natural.y);
        if let Contents::Pixels(image) = &mut picture.contents {
            fitting = fitting.min(1.0);
            self.shown
                .get_or_insert_with(|| Shown::new(ui.ctx(), std::mem::take(image)));
        }
        if ui.rect_contains_pointer(area) {
            let turned = ui.input(|input| input.smooth_scroll_delta().y);
            if turned != 0.0 {
                let zoom = self.zoom.unwrap_or(fitting) * (turned / 200.0).exp();
                self.zoom = Some(zoom.clamp(0.02, 32.0));
            }
        }
        let shown = natural * self.zoom.unwrap_or(fitting);
        if let Contents::Drawing(drawing) = &picture.contents {
            let longest = (shown.max_elem() * points).round() as u32;
            let longest = longest.clamp(1, DRAWING.min(largest_texture(ui)));
            if self.drawing.is_none() && self.drawn != longest {
                self.drawn = longest;
                let drawing = drawing.clone();
                self.drawing = Some(Task::start(ui.ctx(), move || {
                    let pixels = drawing.draw(longest, PICTURE_MEMORY).map_err(broken)?;
                    Ok(picture::to_egui(&pixels.into()))
                }));
            }
        }
        let Some(Shown {
            texture,
            is_transparent,
        }) = &self.shown
        else {
            ui.centered_and_justified(|ui| ui.spinner());
            return;
        };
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
                if *is_transparent {
                    squares(ui, place);
                }
                let whole = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                ui.painter()
                    .image(texture.id(), place, whole, Color32::WHITE);
                response.widget_info(|| {
                    WidgetInfo::labeled(WidgetType::Image, true, format::name(&self.entry))
                });
            });
    }
}
