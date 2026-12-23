//! Shows a file as text, bytes or picture.

use super::{Page, complaint, find::FindBar, icon_button, line};
use crate::{
    app::Act,
    background::Task,
    content::{self, Blocks, ENCODINGS, Text},
    format,
    i18n::{fill, t},
    theme::{self, palette},
};
use egui::{
    Align, Color32, ComboBox, Event, FontId, Frame, Id, Key, Label, Layout, Margin, Panel, Rect,
    RichText, ScrollArea, Sense, TextureHandle, TextureOptions, Ui, UiBuilder, Vec2, WidgetInfo,
    WidgetType, vec2,
};
use egui_phosphor::regular as icon;
use ferro_core::Location;
use ferro_vfs::{Entry, VfsError};

/// More than anybody reads. Bytes can be seen up to the end.
const TEXT_LIMIT: u64 = 32 << 20;
const PICTURE_LIMIT: u64 = 256 << 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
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
    image: egui::ColorImage,
    /// Before it was made smaller to fit into the memory of the graphics card.
    size: [u32; 2],
}

pub struct Viewer {
    place: Location,
    entry: Entry,
    /// `None` until the start of the file is known.
    mode: Option<Mode>,
    text: Part<Text>,
    blocks: Blocks,
    picture: Part<Picture>,
    texture: Option<(TextureHandle, [u32; 2])>,
    /// Factor from pixels to points. `None` fits the picture into the window.
    zoom: Option<f32>,
    wrap: bool,
    /// Row at the top, for text and bytes.
    text_top: u64,
    bytes_top: u64,
    /// Scrolling less than a row.
    rest: f32,
    find: FindBar,
    found: Option<usize>,
}

fn is_picture(entry: &Entry) -> bool {
    let extension = entry.split_name().1.to_ascii_lowercase();
    [
        "png", "jpg", "jpeg", "gif", "bmp", "webp", "ico", "tif", "tiff",
    ]
    .contains(&extension.as_str())
}

impl Viewer {
    pub fn new(place: Location, entry: Entry) -> Self {
        Self {
            blocks: Blocks::new(place.clone()),
            mode: is_picture(&entry).then_some(Mode::Picture),
            place,
            entry,
            text: Part::Unknown,
            picture: Part::Unknown,
            texture: None,
            zoom: None,
            wrap: true,
            text_top: 0,
            bytes_top: 0,
            rest: 0.0,
            find: FindBar::new("viewer-find"),
            found: None,
        }
    }

    fn load_text(&mut self, ui: &Ui, encoding: Option<&'static encoding_rs::Encoding>) {
        let place = self.place.clone();
        let load = move || {
            let (data, is_complete) = content::read_start(&place, TEXT_LIMIT)?;
            Ok(Text::new(data, is_complete, encoding))
        };
        self.text = Part::Loading(Task::start(ui.ctx(), load));
    }

    fn load_picture(&mut self, ui: &Ui) {
        let place = self.place.clone();
        let largest = ui.input(|input| input.max_texture_side).min(8192) as u32;
        let load = move || {
            let (data, _) = content::read_start(&place, PICTURE_LIMIT)?;
            decode(&data, largest).map_err(|error| VfsError::other(error.to_string()))
        };
        self.picture = Part::Loading(Task::start(ui.ctx(), load));
    }

    pub fn is_loading(&self) -> bool {
        matches!(self.text, Part::Loading(_)) || matches!(self.picture, Part::Loading(_))
    }

    fn poll(&mut self, ui: &Ui) {
        self.text.poll();
        self.blocks.poll();
        self.picture.poll();
        if self.mode.is_none() {
            match &self.text {
                Part::Ready(text) => {
                    let is_binary = content::is_binary(&text.data);
                    self.mode = Some(if is_binary { Mode::Bytes } else { Mode::Text });
                }
                Part::Failed(_) => self.mode = Some(Mode::Text),
                Part::Unknown => self.load_text(ui, None),
                Part::Loading(_) => {}
            }
        }
        match self.mode {
            Some(Mode::Text) if matches!(self.text, Part::Unknown) => self.load_text(ui, None),
            Some(Mode::Picture) if matches!(self.picture, Part::Unknown) => self.load_picture(ui),
            _ => {}
        }
    }

    fn keys(&mut self, ui: &Ui, acts: &mut Vec<Act>) {
        let is_typing = self.find.has_keyboard(ui);
        let events = ui.input(|input| input.events.clone());
        for event in events {
            let Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                continue;
            };
            let page = 20;
            match key {
                Key::Escape if self.find.close() => {}
                Key::Escape | Key::F10 => acts.push(Act::ClosePage),
                Key::F4 => self.edit(acts),
                Key::F if modifiers.command => self.open_find(),
                Key::F3 => self.find_next(modifiers.shift),
                _ if is_typing => {}
                Key::Num1 => self.mode = Some(Mode::Text),
                Key::Num2 => self.mode = Some(Mode::Bytes),
                Key::Num3 if is_picture(&self.entry) => self.mode = Some(Mode::Picture),
                Key::W => self.wrap ^= true,
                Key::ArrowUp => self.scroll(-1),
                Key::ArrowDown => self.scroll(1),
                Key::PageUp => self.scroll(-page),
                Key::PageDown | Key::Space => self.scroll(page),
                Key::Home => self.scroll(i64::MIN),
                Key::End => self.scroll(i64::MAX),
                _ => {}
            }
        }
    }

    fn scroll(&mut self, rows: i64) {
        let top = match self.mode {
            Some(Mode::Bytes) => &mut self.bytes_top,
            _ => &mut self.text_top,
        };
        // The end is known where the rows are drawn.
        *top = top.saturating_add_signed(rows);
    }

    fn open_find(&mut self) {
        self.mode = Some(Mode::Text);
        self.find.open();
    }

    fn find_next(&mut self, backwards: bool) {
        if !self.find.is_open() {
            return self.open_find();
        }
        let Part::Ready(text) = &self.text else {
            return;
        };
        self.found = text.find(&self.find.words, self.found, backwards);
        self.find.not_found = self.found.is_none();
        if let Some(row) = self.found {
            // Some lines above it help to understand it.
            self.text_top = row.saturating_sub(4) as u64;
        }
    }

    fn header(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let p = palette(ui);
            ui.label(RichText::new(icon::EYE).size(18.0).color(p.accent_text));
            let name = RichText::new(format::name(&self.entry)).font(theme::semibold(14.0));
            ui.add(Label::new(name).truncate())
                .on_hover_text(format::location(&self.place));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if super::bars::close_button(ui) {
                    acts.push(Act::ClosePage);
                }
                if icon_button(ui, icon::PENCIL_SIMPLE, t().cmd_edit, 28.0).clicked() {
                    self.edit(acts);
                }
                if icon_button(ui, icon::MAGNIFYING_GLASS, t().find, 28.0).clicked() {
                    self.open_find();
                }
                ui.add_space(6.0);
                if self.mode == Some(Mode::Text) {
                    self.text_options(ui);
                }
                if self.mode == Some(Mode::Picture) {
                    self.picture_options(ui);
                }
                ui.add_space(6.0);
                let mut modes = vec![(Mode::Bytes, t().mode_bytes), (Mode::Text, t().mode_text)];
                if is_picture(&self.entry) {
                    modes.push((Mode::Picture, t().mode_picture));
                }
                for (mode, label) in modes {
                    if ui
                        .selectable_label(self.mode == Some(mode), label)
                        .clicked()
                    {
                        self.mode = Some(mode);
                    }
                }
            });
        });
    }

    /// Lets the editor take the place of the viewer.
    fn edit(&self, acts: &mut Vec<Act>) {
        acts.push(Act::ClosePage);
        acts.push(Act::OpenEditor(self.place.clone(), self.entry.clone()));
    }

    fn text_options(&mut self, ui: &mut Ui) {
        ui.toggle_value(&mut self.wrap, t().wrap);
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
            self.found = None;
        }
    }

    fn picture_options(&mut self, ui: &mut Ui) {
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

    fn status(&self, ui: &mut Ui) {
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
        let area = ui.available_rect_before_wrap();
        let color = palette(ui).dim;
        let font = FontId::proportional(12.0);
        line(ui, area, &facts.join("  ·  "), font, color, Align::Min);
    }

    fn body(&mut self, ui: &mut Ui) {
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
            Some(Mode::Text) => self.show_text(ui),
            Some(Mode::Bytes) => self.show_bytes(ui),
            Some(Mode::Picture) => self.show_picture(ui),
            None => {
                ui.centered_and_justified(|ui| ui.spinner());
            }
        }
    }

    fn show_text(&mut self, ui: &mut Ui) {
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
        let last = if self.wrap {
            let advance = super::text_width(ui, "0", font.clone());
            last_top(text, visible, (room.x / advance) as usize)
        } else {
            text.rows.len().saturating_sub(visible)
        };
        let area = scroll_bar(ui, &mut self.text_top, &mut self.rest, last as u64, HEIGHT);
        let mut ui = ui.new_child(UiBuilder::new().max_rect(area));
        ui.set_clip_rect(area);
        let mut top = area.top();
        let mut draw = |ui: &mut Ui, wrap: bool| {
            for index in self.text_top..count {
                if top > area.bottom() {
                    break;
                }
                let index = index as usize;
                let row = text.row(index).replace('\t', "    ");
                let left = area.left() + gutter;
                let place = Rect::from_min_max(egui::pos2(left, top), area.right_bottom());
                let mut row_ui = ui.new_child(UiBuilder::new().max_rect(place).id_salt(index));
                let background = ui.painter().add(egui::Shape::Noop);
                let label = Label::new(RichText::new(row).font(font.clone())).selectable(true);
                let label = if wrap { label.wrap() } else { label.extend() };
                let response = row_ui.add(label);
                let height = response.rect.height().max(HEIGHT);
                let whole = Rect::from_x_y_ranges(area.x_range(), top..=top + height);
                if self.found == Some(index) {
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
        if self.wrap {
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
                    let widest = (self.text_top..count.min(self.text_top + 100))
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
        const WIDTH: u64 = 16;
        let count = self.entry.size.div_ceil(WIDTH);
        let visible = (ui.available_height() / HEIGHT).ceil() as u64;
        let last = (count + 1).saturating_sub(visible);
        let area = scroll_bar(ui, &mut self.bytes_top, &mut self.rest, last, HEIGHT);
        let p = palette(ui);
        let offset = self.bytes_top * WIDTH;
        let left = self.entry.size.saturating_sub(offset).min(visible * WIDTH);
        let Some(data) = self.blocks.get(offset, left as usize, ui.ctx()) else {
            ui.put(area, egui::Spinner::new());
            return;
        };
        let font = FontId::monospace(13.0);
        let painter = ui.painter_at(area);
        let digits = format!("{:x}", self.entry.size).len().max(8);
        let advance = super::text_width(ui, "0", font.clone());
        for (index, row) in data.chunks(WIDTH as usize).enumerate() {
            let top = area.top() + HEIGHT * index as f32;
            let write = |column: usize, text: String, color: Color32| {
                let place = egui::pos2(area.left() + advance * column as f32, top);
                painter.text(place, egui::Align2::LEFT_TOP, text, font.clone(), color);
            };
            let start = offset + index as u64 * WIDTH;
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

impl Page for Viewer {
    fn show(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        self.keys(ui, acts);
        self.poll(ui);
        let frame = |vertical: i8| Frame::new().inner_margin(Margin::symmetric(14, vertical));
        Panel::top("viewer-header")
            .exact_size(44.0)
            .frame(frame(4))
            .show_inside(ui, |ui| self.header(ui, acts));
        Panel::bottom("viewer-status")
            .exact_size(28.0)
            .frame(frame(2))
            .show_inside(ui, |ui| self.status(ui));
        if self.find.is_open() {
            Panel::top("viewer-find-bar")
                .exact_size(42.0)
                .frame(frame(6))
                .show_inside(ui, |ui| {
                    if let Some(backwards) = self.find.show(ui) {
                        self.find_next(backwards);
                    }
                });
        }
        egui::CentralPanel::default()
            .frame(frame(8))
            .show_inside(ui, |ui| self.body(ui));
    }

    fn is_idle(&self) -> bool {
        !self.is_loading()
    }
}

/// The row at the top when the end of a text is on the screen, if rows are
/// broken after `width` characters.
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

/// Takes the space for rows, reacts to the mouse, and draws the bar on the
/// right. `last` is the largest value for `top`. Works with any number of rows,
/// for which the numbers of the ordinary scroll area are not exact enough.
/// Returns the place for the rows.
fn scroll_bar(ui: &mut Ui, top: &mut u64, rest: &mut f32, last: u64, height: f32) -> Rect {
    let area = ui.available_rect_before_wrap();
    let visible = (area.height() / height).floor().max(1.0);
    if ui.rect_contains_pointer(area) {
        *rest -= ui.input(|input| input.smooth_scroll_delta().y) / height;
        let rows = rest.trunc();
        *rest -= rows;
        *top = top.saturating_add_signed(rows as i64);
    }
    let (content, bar) = area.split_left_right_at_x(area.right() - 12.0);
    if last > 0 {
        let p = palette(ui);
        let response = ui.interact(bar, ui.id().with("bar"), Sense::click_and_drag());
        let length = (bar.height() * visible / (visible + last as f32)).max(28.0);
        let room = bar.height() - length;
        if let Some(pointer) = response.interact_pointer_pos() {
            let part = f64::from((pointer.y - bar.top() - length / 2.0) / room);
            *top = (part.clamp(0.0, 1.0) * last as f64).round() as u64;
        }
        *top = (*top).min(last);
        let start = bar.top() + room * (*top as f64 / last as f64) as f32;
        let handle =
            Rect::from_min_size(egui::pos2(bar.right() - 7.0, start), Vec2::new(7.0, length));
        let color = if response.hovered() || response.dragged() {
            p.dim
        } else {
            p.faint.gamma_multiply(0.6)
        };
        ui.painter().rect_filled(handle, 3.5, color);
    }
    *top = (*top).min(last);
    content.with_max_x(content.right() - 4.0)
}

fn decode(data: &[u8], largest: u32) -> image::ImageResult<Picture> {
    use image::{DynamicImage, ImageDecoder, ImageReader, Limits, imageops::FilterType};
    let mut reader = ImageReader::new(std::io::Cursor::new(data)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(1 << 30);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    // Cameras note how they were held instead of turning the picture.
    let orientation = decoder.orientation();
    let mut picture = DynamicImage::from_decoder(decoder)?;
    if let Ok(orientation) = orientation {
        picture.apply_orientation(orientation);
    }
    let size = [picture.width(), picture.height()];
    if size[0] > largest || size[1] > largest {
        picture = picture.resize(largest, largest, FilterType::Triangle);
    }
    let pixels = picture.to_rgba8();
    let dimensions = [pixels.width() as usize, pixels.height() as usize];
    let image = egui::ColorImage::from_rgba_unmultiplied(dimensions, pixels.as_raw());
    Ok(Picture { image, size })
}
