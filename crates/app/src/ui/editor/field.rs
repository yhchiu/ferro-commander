//! The field for the text of the editor.
//!
//! It does the same as the one of egui, but it is made for long texts. That one lays out the
//! whole text, copies it several times for each picture, and keeps up to a hundred copies to
//! undo changes.

use super::{
    history::{Change, History},
    rows::{Place, Rows, Shape},
    words,
};
use crate::{
    syntax::Colors,
    theme::{Palette, palette},
    ui::{colored, fields},
};
use egui::{
    CursorIcon, Event, EventFilter, FontId, Galley, Id, ImeEvent, Key, Modifiers, Pos2, Rect,
    Response, Sense, TextEdit, Ui, WidgetInfo,
    emath::TSTransform,
    output::IMEOutput,
    text::{CCursor, CCursorRange},
    text_selection::{
        accesskit_text::update_accesskit_for_text_widget,
        text_cursor_state::cursor_rect,
        visuals::{paint_text_cursor, paint_text_selection},
    },
    vec2,
};
use std::{ops::Range, sync::Arc};

/// Everything that can change how the rows look.
type Version = (u64, u64, *const Palette);

/// Some rows with their colours.
#[derive(Clone)]
struct Part {
    galley: Arc<Galley>,
    rows: Range<usize>,
    first_char: usize,
    version: Version,
}

impl Part {
    fn chars(&self) -> Range<usize> {
        self.first_char..self.first_char + self.galley.end().index
    }

    /// The same selection, as far as it is in this part.
    fn selection(&self, range: &CCursorRange) -> CCursorRange {
        let chars = self.chars();
        let inside = |cursor: CCursor| CCursor {
            index: cursor.index.clamp(chars.start, chars.end) - chars.start,
            ..cursor
        };
        CCursorRange {
            primary: inside(range.primary),
            secondary: inside(range.secondary),
            h_pos: None,
        }
    }
}

/// What an input method does.
#[derive(Default)]
struct Composing {
    is_enabled: bool,
    /// There is a text that is not final yet.
    has_text: bool,
    selected: CCursorRange,
}

/// How far the text is scrolled, and what fits.
#[derive(Clone, Copy)]
pub struct View {
    pub offset: f32,
    pub height: f32,
}

pub struct Field {
    id: Id,
    rows: Option<Rows>,
    history: History,
    part: Option<Part>,
    /// What programs got that read the screen aloud.
    spoken: Option<Part>,
    composing: Composing,
    /// When a key was pressed, or something was clicked.
    used: f64,
    /// Where the selection should be seen the next time.
    is_revealing: bool,
    pub view: Option<View>,
    /// Where to scroll to, because the rows are elsewhere now.
    pub offset: Option<f32>,
}

fn selected(range: &CCursorRange) -> Range<usize> {
    range.as_sorted_char_range()
}

impl Field {
    pub fn new(id: Id) -> Self {
        Self {
            id,
            rows: None,
            history: History::default(),
            part: None,
            spoken: None,
            composing: Composing::default(),
            used: 0.0,
            is_revealing: false,
            view: None,
            offset: None,
        }
    }

    fn cursor(&self, ui: &Ui) -> Option<CCursorRange> {
        TextEdit::load_state(ui.ctx(), self.id)?.cursor.char_range()
    }

    fn set_cursor(&self, ui: &Ui, range: CCursorRange) {
        // The functions for all fields look for it there.
        let mut state = TextEdit::load_state(ui.ctx(), self.id).unwrap_or_default();
        state.cursor.set_char_range(Some(range));
        state.store(ui.ctx(), self.id);
    }

    /// Where the cursor is.
    pub fn place(&self, ui: &Ui, text: &str) -> Place {
        let cursor = self.cursor(ui).unwrap_or_default().primary;
        let rows = self.rows.as_ref();
        rows.map_or_else(Place::default, |rows| {
            rows.place_of_char(text, cursor.index)
        })
    }

    /// What is selected, in bytes.
    pub fn selection(&self, ui: &Ui, text: &str) -> Range<usize> {
        let range = selected(&self.cursor(ui).unwrap_or_default());
        let Some(rows) = &self.rows else { return 0..0 };
        let place = |char| rows.place_of_char(text, char).byte;
        place(range.start)..place(range.end)
    }

    /// Selects a part of the text and makes sure that it can be seen.
    pub fn select(&mut self, ui: &Ui, text: &str, place: Range<usize>) {
        let start = text[..place.start].chars().count();
        let end = start + text[place].chars().count();
        self.set_cursor(
            ui,
            CCursorRange::two(CCursor::new(start), CCursor::new(end)),
        );
        self.is_revealing = true;
    }

    /// Puts another text in the place of the old one, in a single step that can be undone.
    pub fn replace(&mut self, ui: &Ui, text: &mut String, new: String, selection: Range<usize>) {
        let before = self.cursor(ui).unwrap_or_default();
        let change = Change::between(text, &new);
        let place = change.at..change.at + change.old.len();
        let length = change.new.len();
        *text = new;
        if let Some(rows) = &mut self.rows {
            ui.fonts_mut(|fonts| rows.changed(fonts, text, place, length));
        }
        self.select(ui, text, selection);
        let after = self.cursor(ui).unwrap_or_default();
        self.history.close_with(change, before, after);
    }

    /// Shows the field. It is as large as the text, so it has to be in an area that scrolls.
    pub fn show_with_menu(
        &mut self,
        ui: &mut Ui,
        text: &mut String,
        font: &FontId,
        colors: Option<&Colors>,
    ) -> Response {
        let field = std::cell::RefCell::new(self);
        let show = |ui: &mut Ui| {
            let response = field.borrow_mut().show(ui, text, font, colors);
            (response, !text.is_empty())
        };
        let is_selected = |pointer: Pos2, response: &Response, range: &CCursorRange| {
            let field = field.borrow();
            field.is_selected_at(pointer, response.rect, range)
        };
        let id = field.borrow().id;
        fields::around(ui, id, show, is_selected)
    }

    fn show(
        &mut self,
        ui: &mut Ui,
        text: &mut String,
        font: &FontId,
        colors: Option<&Colors>,
    ) -> Response {
        let room = ui.available_size();
        let shape = Shape {
            font: font.clone(),
            width: room.x.max(24.0),
            scale: ui.ctx().pixels_per_point(),
        };
        let mut rows = self.rows_for(ui, text, &shape);
        let filter = EventFilter {
            tab: true,
            horizontal_arrows: true,
            vertical_arrows: true,
            escape: false,
        };
        // The text can be another one than the last time.
        let mut cursor = self.cursor(ui).unwrap_or_default();
        let end = rows.galley().end().index;
        for cursor in [&mut cursor.primary, &mut cursor.secondary] {
            cursor.index = cursor.index.min(end);
        }
        self.set_cursor(ui, cursor);
        let before = cursor;
        let had_focus = ui.memory(|memory| memory.has_focus(self.id));
        let mut is_changed = false;
        if had_focus {
            ui.memory_mut(|memory| memory.set_focus_lock_filter(self.id, filter));
            for event in ui.input(|input| input.filtered_events(&filter)) {
                is_changed |= self.event(ui, &mut rows, text, &event, &mut cursor);
            }
            self.set_cursor(ui, cursor);
        }

        let size = vec2(shape.width, rows.galley().rect.height().max(room.y));
        let (_, area) = ui.allocate_space(size);
        let can_select = had_focus || !ui.input(|input| input.has_touch_screen());
        let sense = match can_select {
            true => Sense::click_and_drag(),
            false => Sense::click(),
        };
        let mut response = ui.interact(area, self.id, sense);
        if is_changed {
            response.mark_changed();
        }
        self.pointer(ui, &rows, text, &response);
        let is_moved = is_changed || had_focus && cursor != before;
        let cursor = self.cursor(ui).unwrap_or(cursor);
        if is_moved || response.is_pointer_button_down_on() {
            self.used = ui.input(|input| input.time);
        }
        self.composing_ends(ui, &response);

        let top = area.min;
        let visible = ui.clip_rect().intersect(area).y_range();
        let height = rows.row_height();
        let row = |y: f32| ((y - top.y) / height).max(0.0) as usize;
        let visible = row(visible.min)..(row(visible.max) + 1).min(rows.count());
        let visible = visible.start.min(visible.end)..visible.end;
        let at = rows.row_of(cursor.primary);
        ui.fonts_mut(|fonts| {
            rows.see(fonts, text, visible.clone());
            rows.look(fonts, text, at..at + 1);
        });

        let part = self.part(ui, &rows, text, visible.clone(), colors);
        let painter = ui.painter_at(area.expand(1.0));
        let mut galley = part.galley.clone();
        let selection = part.selection(&cursor);
        paint_text_selection(&mut galley, ui.visuals(), &selection, None);
        let color = ui.visuals().widgets.inactive.text_color();
        let place = top + vec2(0.0, part.rows.start as f32 * height);
        painter.galley(place, galley, color);

        let least = ui.fonts_mut(|fonts| fonts.row_height(font));
        let cursor_at = cursor_rect(rows.galley(), &cursor.primary, least);
        let cursor_at = cursor_at.translate(top.to_vec2());
        if ui.memory(|memory| memory.has_focus(self.id)) {
            if is_moved {
                ui.scroll_to_rect(cursor_at, None);
            }
            // Nobody can type into a window that is not active.
            if ui.input(|input| input.focused) {
                let since = ui.input(|input| input.time) - self.used;
                paint_text_cursor(ui, &painter, cursor_at, since);
            }
            self.tell_input_method(ui, area, cursor_at);
        }
        if std::mem::take(&mut self.is_revealing) {
            ui.scroll_to_rect(cursor_at.expand(80.0), None);
        }
        if response.hovered() {
            ui.set_cursor_icon(CursorIcon::Text);
            ui.output_mut(|output| output.mutable_text_under_cursor = true);
        }
        self.speak(ui, &rows, &response, visible, top, &cursor);
        self.rows = Some(rows);
        response
    }

    /// Whether what is selected is at this place of the screen.
    fn is_selected_at(&self, place: Pos2, area: Rect, range: &CCursorRange) -> bool {
        let Some(rows) = &self.rows else { return false };
        let at = rows.galley().cursor_from_pos(place - area.min).index;
        let range = selected(range);
        range.start <= at && at <= range.end
    }

    /// The rows for this size. The one at the top stays there, unless the cursor would get
    /// out of sight.
    fn rows_for(&mut self, ui: &Ui, text: &str, shape: &Shape) -> Rows {
        let Some(mut rows) = self.rows.take() else {
            return ui.fonts_mut(|fonts| Rows::new(fonts, shape.clone(), text));
        };
        let height = rows.row_height();
        let cursor = self.cursor(ui).unwrap_or_default().primary;
        let old = self.view.map(|view| {
            let top = view.offset / height;
            let row = (top as usize).min(rows.count() - 1);
            let at = rows.row_of(cursor) as f32 * height;
            let is_visible = at + height > view.offset && at < view.offset + view.height;
            let char = rows.beginning_of(row).char;
            (view, char, (top - row as f32).clamp(0.0, 1.0), is_visible)
        });
        if !ui.fonts_mut(|fonts| rows.update(fonts, shape, text)) {
            return rows;
        }
        if let Some((view, char, hidden, was_visible)) = old {
            let height = rows.row_height();
            let top = rows.place_of_char(text, char).row as f32;
            let mut offset = (top + hidden) * height;
            if was_visible {
                let below = (rows.row_of(cursor) + 1) as f32 * height + 4.0 - view.height;
                offset = offset.max(below);
            }
            self.offset = Some(offset.max(0.0));
        }
        rows
    }

    /// Puts something in the place of some characters. Returns where it ends.
    fn put(
        &mut self,
        ui: &Ui,
        rows: &mut Rows,
        text: &mut String,
        place: Range<usize>,
        new: &str,
        cursor: &CCursorRange,
    ) -> CCursorRange {
        let start = rows.place_of_char(text, place.start).byte;
        let end = rows.place_of_char(text, place.end).byte;
        let time = ui.input(|input| input.time);
        let is_going_on = self.composing.has_text;
        let history = &mut self.history;
        history.change(time, text, start..end, new, *cursor, is_going_on);
        text.replace_range(start..end, new);
        ui.fonts_mut(|fonts| rows.changed(fonts, text, start..end, new.len()));
        let after = CCursorRange::one(CCursor {
            index: place.start + new.chars().count(),
            prefer_next_row: true,
        });
        self.history.select(after);
        after
    }

    fn follow(
        ui: &Ui,
        rows: &mut Rows,
        text: &mut String,
        step: Option<(Change, CCursorRange)>,
    ) -> Option<CCursorRange> {
        let (change, cursor) = step?;
        let place = change.at..change.at + change.old.len();
        text.replace_range(place.clone(), &change.new);
        ui.fonts_mut(|fonts| rows.changed(fonts, text, place, change.new.len()));
        Some(cursor)
    }

    /// Returns whether the text was changed.
    fn event(
        &mut self,
        ui: &Ui,
        rows: &mut Rows,
        text: &mut String,
        event: &Event,
        cursor: &mut CCursorRange,
    ) -> bool {
        let range = selected(cursor);
        let (text_place, new) = match event {
            Event::Copy | Event::Cut => {
                if range.is_empty() {
                    return false;
                }
                let place = |char| rows.place_of_char(text, char).byte;
                let part = &text[place(range.start)..place(range.end)];
                ui.copy_text(part.to_owned());
                if *event == Event::Copy {
                    return false;
                }
                (range, "")
            }
            Event::Paste(new) if !new.is_empty() => (range, &**new),
            // Enter is a key of its own.
            Event::Text(new) if !matches!(&**new, "" | "\n" | "\r") => (range, &**new),
            Event::Ime(event) => return self.compose(ui, rows, text, event, cursor),
            Event::AccessKitActionRequest(_) => {
                self.selected_aloud(ui, event, cursor);
                return false;
            }
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                let (undo, redo) = (Modifiers::COMMAND, Modifiers::COMMAND | Modifiers::SHIFT);
                let is_redo = *key == Key::Z && modifiers.matches_logically(redo)
                    || *key == Key::Y && modifiers.matches_logically(undo);
                let is_undo = *key == Key::Z && modifiers.matches_logically(undo);
                if is_redo || is_undo {
                    let step = match is_redo {
                        true => self.history.redo(),
                        false => self.history.undo(),
                    };
                    let after = Self::follow(ui, rows, text, step);
                    *cursor = after.unwrap_or(*cursor);
                    return after.is_some();
                }
                if *key == Key::Tab && modifiers.shift {
                    return self.less_indented(ui, rows, text, cursor);
                }
                match key_change(ui, rows, text, *key, modifiers, cursor) {
                    Some((place, new)) => (place, new),
                    None => {
                        move_cursor(ui, rows, text, event, *key, modifiers, cursor, self.id);
                        return false;
                    }
                }
            }
            _ => return false,
        };
        if text_place.is_empty() && new.is_empty() {
            // There is nothing to delete.
            *cursor = CCursorRange::one(cursor.primary);
            return false;
        }
        *cursor = self.put(ui, rows, text, text_place, new, cursor);
        true
    }

    /// Moves the line of the cursor to the left. Returns whether it could.
    fn less_indented(
        &mut self,
        ui: &Ui,
        rows: &mut Rows,
        text: &mut String,
        cursor: &mut CCursorRange,
    ) -> bool {
        const INDENTATION: &str = "    ";
        let [first, _] = cursor.sorted_cursors();
        let line = rows.place_of_char(text, first.index);
        let rest = &text[line.line_byte..];
        let count = match rest.starts_with('\t') {
            true => 1,
            false if rest.starts_with(INDENTATION) => INDENTATION.len(),
            false => return false,
        };
        let start = line.line_char;
        self.put(ui, rows, text, start..start + count, "", cursor);
        let moved = |cursor: CCursor| CCursor {
            index: cursor.index.saturating_sub(count).max(start),
            ..cursor
        };
        cursor.primary = moved(cursor.primary);
        cursor.secondary = moved(cursor.secondary);
        self.history.select(*cursor);
        true
    }

    /// What an input method has to say.
    fn compose(
        &mut self,
        ui: &Ui,
        rows: &mut Rows,
        text: &mut String,
        event: &ImeEvent,
        cursor: &mut CCursorRange,
    ) -> bool {
        let range = selected(cursor);
        match event {
            ImeEvent::Enabled => {
                (self.composing.is_enabled, self.composing.selected) = (true, *cursor);
                false
            }
            ImeEvent::Disabled => {
                self.composing.is_enabled = false;
                false
            }
            // Enter is a key of its own.
            ImeEvent::Preedit(new) | ImeEvent::Commit(new) if matches!(&**new, "\n" | "\r") => {
                false
            }
            ImeEvent::Preedit(new) => {
                self.composing.selected = *cursor;
                let is_text = !range.is_empty() || !new.is_empty();
                if is_text {
                    let end = self.put(ui, rows, text, range.clone(), new, cursor);
                    let start = CCursor {
                        index: range.start,
                        prefer_next_row: true,
                    };
                    *cursor = CCursorRange::two(start, end.primary);
                }
                self.composing.has_text = !new.is_empty();
                is_text
            }
            ImeEvent::Commit(new) => {
                self.composing.is_enabled = false;
                // The user may have clicked elsewhere meanwhile.
                let is_here = cursor.secondary.index == self.composing.selected.secondary.index;
                let new = if is_here { &**new } else { "" };
                let is_text = !range.is_empty() || !new.is_empty();
                if is_text {
                    *cursor = self.put(ui, rows, text, range, new, cursor);
                }
                self.composing.has_text = false;
                is_text
            }
        }
    }

    /// An input method begins anew in another field.
    fn composing_ends(&mut self, ui: &Ui, response: &Response) {
        if !self.composing.is_enabled || !(response.gained_focus() || response.lost_focus()) {
            return;
        }
        self.composing = Composing::default();
        if let Some(cursor) = self.cursor(ui) {
            self.set_cursor(ui, CCursorRange::one(cursor.primary));
        }
        ui.input_mut(|input| input.events.retain(|event| !matches!(event, Event::Ime(_))));
    }

    fn tell_input_method(&self, ui: &Ui, area: Rect, cursor: Rect) {
        let layer = ui.ctx().layer_transform_to_global(ui.layer_id());
        let layer = layer.unwrap_or_default();
        ui.output_mut(|output| {
            output.ime = Some(IMEOutput {
                rect: layer * area,
                cursor_rect: layer * cursor,
            });
        });
    }

    /// Selects with the mouse.
    fn pointer(&mut self, ui: &Ui, rows: &Rows, text: &str, response: &Response) {
        let Some(pointer) = response.interact_pointer_pos() else {
            return;
        };
        let at = rows.galley().cursor_from_pos(pointer - response.rect.min);
        let mut state = TextEdit::load_state(ui.ctx(), self.id).unwrap_or_default();
        let is_whole = response.triple_clicked();
        let has_moved = if is_whole || response.double_clicked() {
            let byte = rows.place_of_char(text, at.index).byte;
            let place = match is_whole {
                true => words::line(text, byte),
                false => words::around(text, byte),
            };
            let cursor = |byte| CCursor::new(rows.place_of_byte(text, byte).char);
            let range = CCursorRange::two(cursor(place.start), cursor(place.end));
            state.cursor.set_char_range(Some(range));
            true
        } else {
            let is_dragged = ui.ctx().is_being_dragged(response.id);
            let cursor = &mut state.cursor;
            cursor.pointer_interaction(ui, response, at, rows.galley(), is_dragged)
        };
        if has_moved || response.clicked() {
            ui.memory_mut(|memory| memory.request_focus(self.id));
            state.store(ui.ctx(), self.id);
        }
    }

    /// The rows that can be seen and some around them, with their colours.
    fn part(
        &mut self,
        ui: &Ui,
        rows: &Rows,
        text: &str,
        visible: Range<usize>,
        colors: Option<&Colors>,
    ) -> Part {
        let p = palette(ui);
        if let Some(colors) = colors {
            colors.set_text(text);
        }
        let revision = colors.map_or(0, Colors::revision);
        let version = (rows.revision(), revision, std::ptr::from_ref(p));
        let is_good = |part: &&Part| {
            part.version == version
                && part.rows.start <= visible.start
                && visible.end <= part.rows.end
        };
        if let Some(part) = self.part.as_ref().filter(is_good) {
            return part.clone();
        }
        let range = rows.seen();
        let mut galley = rows.part(range.clone());
        let first = rows.beginning_of(range.start);
        if let Some(colors) = colors {
            let mut look = colors.look();
            let (mut line, mut offset) = (first.line, first.byte - first.line_byte);
            for (row, bytes) in galley.rows.iter_mut().zip(rows.bytes(range.clone())) {
                colored::paint(&mut row.row, look.line(line), offset, p);
                (line, offset) = match row.ends_with_newline {
                    true => (line + 1, 0),
                    false => (line, offset + bytes),
                };
            }
        }
        let part = Part {
            galley: Arc::new(galley),
            rows: range,
            first_char: first.char,
            version,
        };
        self.part = Some(part.clone());
        part
    }

    /// Tells programs that read the screen aloud what can be seen. For the whole text this
    /// would take as much memory as laying out all of it.
    fn speak(
        &mut self,
        ui: &Ui,
        rows: &Rows,
        response: &Response,
        visible: Range<usize>,
        top: Pos2,
        cursor: &CCursorRange,
    ) {
        let context = ui.ctx();
        self.spoken = None;
        if context.accesskit_node_builder(self.id, |_| ()).is_none() {
            return;
        }
        let part = Part {
            galley: Arc::new(rows.part(visible.clone())),
            first_char: rows.beginning_of(visible.start).char,
            rows: visible,
            version: (0, 0, std::ptr::null()),
        };
        let text = |row: &egui::epaint::text::PlacedRow| {
            let end = row.ends_with_newline.then_some('\n');
            row.glyphs
                .iter()
                .map(|glyph| glyph.chr)
                .chain(end)
                .collect::<String>()
        };
        let text: String = part.galley.rows.iter().map(text).collect();
        response.widget_info(|| WidgetInfo::text_edit(ui.is_enabled(), &text, &text, ""));
        let place = top.to_vec2() + vec2(0.0, part.rows.start as f32 * rows.row_height());
        update_accesskit_for_text_widget(
            context,
            self.id,
            Some(part.selection(cursor)),
            egui::accesskit::Role::MultilineTextInput,
            TSTransform::from_translation(place),
            &part.galley,
        );
        self.spoken = Some(part);
    }

    /// Such a program selects something. It only knows the rows that it got.
    fn selected_aloud(&self, ui: &Ui, event: &Event, cursor: &mut CCursorRange) {
        let Some(part) = &self.spoken else { return };
        let mut range = part.selection(cursor);
        if range.on_event(ui.os(), event, &part.galley, self.id) {
            range.primary.index += part.first_char;
            range.secondary.index += part.first_char;
            *cursor = range;
        }
    }
}

/// What a key puts in the place of which characters, if it does. Both can be empty.
fn key_change(
    ui: &Ui,
    rows: &Rows,
    text: &str,
    key: Key,
    modifiers: &Modifiers,
    cursor: &CCursorRange,
) -> Option<(Range<usize>, &'static str)> {
    let range = selected(cursor);
    let byte = |char: usize| rows.place_of_char(text, char).byte;
    let char = |byte: usize| rows.place_of_byte(text, byte).char;
    let is_word = modifiers.alt || modifiers.ctrl;
    let line = |at: usize| {
        let line = words::line(text, byte(at));
        char(line.start)..char(line.end)
    };
    let end = rows.galley().end().index;
    let before = |at: usize| at.saturating_sub(1)..at;
    let after = |at: usize| at..(at + 1).min(end);
    let is_free = range.is_empty();
    let place = match key {
        Key::Enter if modifiers.matches_logically(Modifiers::NONE) => {
            return Some((range, "\n"));
        }
        Key::Tab => return Some((range, "\t")),
        Key::Backspace | Key::Delete | Key::H | Key::K | Key::U | Key::W => {
            let is_control = modifiers.ctrl && !modifiers.alt;
            match key {
                // This is the same as cutting something out.
                Key::Delete if modifiers.shift && ui.os() == egui::os::OperatingSystem::Windows => {
                    return None;
                }
                Key::H | Key::K | Key::U | Key::W if !is_control => return None,
                Key::U => match line(range.start).start..range.end {
                    empty if empty.is_empty() => before(range.start),
                    some => some,
                },
                Key::K => match range.start..line(range.end).end {
                    empty if empty.is_empty() => after(range.start),
                    some => some,
                },
                _ if !is_free => range,
                Key::W => char(words::previous(text, byte(range.start)))..range.start,
                Key::Backspace if is_word => {
                    char(words::previous(text, byte(range.start)))..range.start
                }
                Key::Backspace | Key::H => before(range.start),
                _ if is_word => range.start..char(words::next(text, byte(range.start))),
                _ => after(range.start),
            }
        }
        _ => return None,
    };
    Some((place, ""))
}

#[expect(clippy::too_many_arguments)]
fn move_cursor(
    ui: &Ui,
    rows: &mut Rows,
    text: &str,
    event: &Event,
    key: Key,
    modifiers: &Modifiers,
    cursor: &mut CCursorRange,
    id: Id,
) {
    let is_word = modifiers.ctrl || modifiers.alt;
    if is_word && matches!(key, Key::ArrowLeft | Key::ArrowRight) {
        let at = rows.place_of_char(text, cursor.primary.index).byte;
        let is_left = key == Key::ArrowLeft;
        let to = match is_left {
            true => words::previous(text, at),
            false => words::next(text, at),
        };
        cursor.primary = CCursor {
            index: rows.place_of_byte(text, to).char,
            prefer_next_row: is_left,
        };
        cursor.h_pos = None;
        if !modifiers.shift {
            cursor.secondary = cursor.primary;
        }
        return;
    }
    if matches!(key, Key::ArrowUp | Key::ArrowDown) {
        // The cursor stays in its column, so all characters around it have to be there.
        let at = rows.row_of(cursor.primary);
        let near = at.saturating_sub(1)..at + 2;
        ui.fonts_mut(|fonts| rows.look(fonts, text, near));
    }
    cursor.on_event(ui.os(), event, rows.galley(), id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Context, Margin, PointerButton, RawInput, ScrollArea};

    const FONT: FontId = FontId::monospace(13.0);

    /// Both fields get the same events. They have contexts of their own.
    struct Both {
        mine: Context,
        usual: Context,
        field: Field,
        texts: [String; 2],
        /// How far they are scrolled, and how large everything is.
        views: [(egui::Vec2, egui::Vec2); 2],
        size: egui::Vec2,
        time: f64,
        /// Only mine gets events.
        is_alone: bool,
    }

    impl Both {
        fn new(text: &str, size: egui::Vec2) -> Self {
            let id = Id::new("text");
            let mut both = Self {
                mine: Context::default(),
                usual: Context::default(),
                field: Field::new(id),
                texts: [text.to_owned(), text.to_owned()],
                views: Default::default(),
                size,
                time: 0.0,
                is_alone: false,
            };
            both.events(Vec::new(), Modifiers::NONE);
            for context in [&both.mine, &both.usual] {
                context.memory_mut(|memory| memory.request_focus(id));
                let mut state = TextEdit::load_state(context, id).unwrap_or_default();
                let start = CCursorRange::one(CCursor::new(0));
                state.cursor.set_char_range(Some(start));
                state.store(context, id);
            }
            both.events(Vec::new(), Modifiers::NONE);
            both
        }

        fn events(&mut self, events: Vec<Event>, modifiers: Modifiers) {
            self.time += 0.02;
            let input = || RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
                time: Some(self.time),
                events: events.clone(),
                modifiers,
                ..RawInput::default()
            };
            let (id, field) = (self.field.id, &mut self.field);
            let [mine, usual] = &mut self.texts;
            let [a, b] = &mut self.views;
            let area = || ScrollArea::both().auto_shrink(false).animated(false);
            _ = self.mine.run_ui(input(), |ui| {
                let shown = area().show(ui, |ui| {
                    field.show(ui, mine, &FONT, None);
                });
                *a = (shown.state.offset, shown.content_size);
            });
            if self.is_alone {
                return;
            }
            _ = self.usual.run_ui(input(), |ui| {
                let shown = area().show(ui, |ui| {
                    let edit = TextEdit::multiline(usual)
                        .id(id)
                        .font(FONT)
                        .frame(egui::Frame::NONE)
                        .margin(Margin::ZERO)
                        .desired_width(f32::INFINITY)
                        .min_size(ui.available_size())
                        .lock_focus(true);
                    edit.show(ui);
                });
                *b = (shown.state.offset, shown.content_size);
            });
        }

        fn key(&mut self, key: Key, modifiers: Modifiers) {
            let event = Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            };
            self.events(vec![event], modifiers);
        }

        fn button(&mut self, pos: Pos2, pressed: bool, modifiers: Modifiers) {
            let event = Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers,
            };
            self.events(vec![event], modifiers);
        }

        fn cursor(context: &Context, id: Id) -> [CCursor; 2] {
            let state = TextEdit::load_state(context, id).unwrap();
            let range = state.cursor.char_range().unwrap_or_default();
            [range.primary, range.secondary]
        }

        /// Clicks several times in mine. That one sometimes selects the end of the line before
        /// as well, or even panics.
        fn clicks(&mut self, place: Pos2, count: usize) {
            let id = self.field.id;
            // Not together with what was done before.
            self.time += 2.0;
            self.is_alone = true;
            self.events(vec![Event::PointerMoved(place)], Modifiers::NONE);
            for _ in 0..count {
                self.button(place, true, Modifiers::NONE);
                self.button(place, false, Modifiers::NONE);
            }
            self.time += 2.0;
            self.is_alone = false;
            self.events(vec![Event::PointerMoved(place)], Modifiers::NONE);

            let places = Self::cursor(&self.mine, id).map(|cursor| cursor.index);
            let (from, to) = (places[0].min(places[1]), places[0].max(places[1]));
            let text = &self.texts[0];
            let mine: String = text.chars().skip(from).take(to - from).collect();
            assert!(!mine.contains('\n'), "{mine:?}");
            if count == 3 {
                let is_end = |at: Option<char>| at.is_none_or(|at| at == '\n');
                assert!(is_end(text.chars().take(from).last()), "{mine:?}");
                assert!(is_end(text.chars().nth(to)), "{mine:?}");
            }
            self.put_right();
        }

        /// egui rounds the places of characters to pixels, which depends on what is before
        /// the row. So a click between two of them can hit the other one.
        fn check_click(&self, what: &str) {
            let id = self.field.id;
            let [mine, usual] = [&self.mine, &self.usual].map(|it| Self::cursor(it, id));
            for (a, b) in mine.into_iter().zip(usual) {
                assert!(a.index.abs_diff(b.index) <= 1, "{what}: {a:?} {b:?}");
            }
            self.put_right();
        }

        /// Selects in the other one what is selected in mine.
        fn put_right(&self) {
            let state = TextEdit::load_state(&self.mine, self.field.id).unwrap();
            state.store(&self.usual, self.field.id);
        }

        fn compare(&self, what: &str) {
            assert_eq!(self.texts[0], self.texts[1], "{what}");
            assert_eq!(self.views[0].0.y, self.views[1].0.y, "{what}");
            // Mine always fills the area, which is never smaller than this.
            let height = self.views[1].1.y.max(64.0);
            assert_eq!(self.views[0].1.y, height, "{what}");
            let [mine, usual] = [&self.mine, &self.usual];
            let [a, b] = [mine, usual].map(|context| Self::cursor(context, self.field.id));
            assert_eq!(a.map(|it| it.index), b.map(|it| it.index), "{what}");
            // The cursor stands at the same place.
            let rows = self.field.rows.as_ref().unwrap();
            let text = &self.texts[0];
            let job = |ui: &egui::text::LayoutJob| mine.fonts_mut(|it| it.layout_job(ui.clone()));
            let color = egui::Color32::WHITE;
            let job = job(&egui::text::LayoutJob::simple(
                text.clone(),
                FONT,
                color,
                self.size.x,
            ));
            for (a, b) in a.into_iter().zip(b) {
                let (row, usual) = (rows.row_of(a), job.layout_from_cursor(b).row);
                assert_eq!(row, usual, "{what}: {a:?} {b:?}");
            }
        }
    }

    struct Random(u64);

    impl Random {
        fn next(&mut self, most: usize) -> usize {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005);
            self.0 = self.0.wrapping_add(1);
            (self.0 >> 33) as usize % most
        }

        fn one<T: Clone>(&mut self, all: &[T]) -> T {
            all[self.next(all.len())].clone()
        }
    }

    #[test]
    fn it_does_the_same_as_the_field_of_egui() {
        let text = "The first line, with some words.\n\n\tindented 中文 字\n    four spaces\n\
                    a much longer line that does not fit into the field and has to be wrapped \
                    somewhere, perhaps/even-twice\nend 😀\n";
        // That one is not smaller than this, even without a text.
        const HEIGHT: f32 = 60.0;
        let keys = [
            Key::ArrowLeft,
            Key::ArrowRight,
            Key::ArrowUp,
            Key::ArrowDown,
            Key::ArrowUp,
            Key::ArrowDown,
            Key::Home,
            Key::End,
            Key::Backspace,
            Key::Delete,
            Key::Enter,
            Key::Tab,
        ];
        let modifiers = [
            Modifiers::NONE,
            Modifiers::NONE,
            Modifiers::SHIFT,
            Modifiers::CTRL | Modifiers::COMMAND,
            Modifiers::CTRL | Modifiers::COMMAND | Modifiers::SHIFT,
            Modifiers::ALT,
        ];
        for seed in 0..60 {
            let mut random = Random(seed);
            let width = [120.0, 300.0, 2000.0][seed as usize % 3];
            let mut both = Both::new(text, vec2(width, HEIGHT));
            let mut done = Vec::new();
            for _ in 0..80 {
                let what;
                match random.next(14) {
                    0 | 1 => {
                        let new = random.one(&["a", "字", " ", "word", "x\ny"]);
                        what = format!("type {new:?}");
                        both.events(vec![Event::Text(new.to_owned())], Modifiers::NONE);
                    }
                    2 => {
                        let new = random.one(&["pasted", "two\nlines\n", ""]);
                        what = format!("paste {new:?}");
                        both.events(vec![Event::Paste(new.to_owned())], Modifiers::NONE);
                    }
                    3 => {
                        what = "cut".to_owned();
                        both.events(vec![Event::Cut], Modifiers::NONE);
                    }
                    4 => {
                        // Not on the scroll bar.
                        let x = random.next(width as usize - 20) as f32;
                        let place = egui::pos2(x, random.next(HEIGHT as usize) as f32);
                        let modifiers = random.one(&[Modifiers::NONE, Modifiers::SHIFT]);
                        both.events(vec![Event::PointerMoved(place)], modifiers);
                        both.button(place, true, modifiers);
                        let to = place + vec2(random.next(60) as f32, random.next(30) as f32);
                        let is_dragged = random.next(2) == 0;
                        let end = if is_dragged { to } else { place };
                        both.events(vec![Event::PointerMoved(end)], modifiers);
                        both.button(end, false, modifiers);
                        // Not a double click.
                        both.time += 2.0;
                        what = format!("mouse {place} {end} {modifiers:?}");
                        both.check_click(&what);
                    }
                    5 => {
                        // Not on the scroll bar.
                        let x = random.next(width as usize - 20) as f32;
                        let place = egui::pos2(x, random.next(HEIGHT as usize) as f32);
                        let count = 2 + random.next(2);
                        both.clicks(place, count);
                        what = format!("{count} clicks {place}");
                    }
                    6 => {
                        let last = random.one(&["中", "", "中文"]);
                        what = format!("compose {last:?}");
                        let ime = |event| vec![Event::Ime(event)];
                        both.events(ime(ImeEvent::Enabled), Modifiers::NONE);
                        for text in ["ㄓ", "ㄓㄨ", "ㄓㄨㄥ", ""] {
                            both.events(ime(ImeEvent::Preedit(text.into())), Modifiers::NONE);
                            both.compare(&format!("{what} {text}"));
                        }
                        both.events(ime(ImeEvent::Commit(last.into())), Modifiers::NONE);
                    }
                    7 => {
                        let modifiers = Modifiers::CTRL | Modifiers::COMMAND;
                        let key = random.one(&[Key::K, Key::U, Key::W, Key::A]);
                        what = format!("{key:?} {modifiers:?}");
                        both.key(key, modifiers);
                    }
                    _ => {
                        let (key, modifiers) = (random.one(&keys), random.one(&modifiers));
                        // This is different: the selection stays.
                        if key == Key::Tab && modifiers != Modifiers::NONE {
                            continue;
                        }
                        what = format!("{key:?} {modifiers:?}");
                        both.key(key, modifiers);
                    }
                }
                done.push(what);
                let last = &done[done.len().saturating_sub(6)..];
                both.compare(&format!("{seed}: {last:?}\n{}", both.texts[1]));
            }
        }
    }

    /// Only mine.
    fn alone(text: &str, size: egui::Vec2) -> Both {
        let mut mine = Both::new(text, size);
        mine.is_alone = true;
        mine
    }

    fn select(both: &Both, from: usize, to: usize) {
        let mut state = TextEdit::load_state(&both.mine, both.field.id).unwrap();
        let range = CCursorRange::two(CCursor::new(from), CCursor::new(to));
        state.cursor.set_char_range(Some(range));
        state.store(&both.mine, both.field.id);
    }

    const COMMAND: Modifiers = Modifiers {
        ctrl: true,
        command: true,
        ..Modifiers::NONE
    };

    #[test]
    fn everything_can_be_undone() {
        let text = "first line\n\tsecond 字\n\nlast".repeat(3);
        let mut mine = alone(&text, vec2(200.0, 100.0));
        let mut random = Random(5);
        let mut texts = vec![text.clone()];
        for _ in 0..1000 {
            // Some follow each other closely.
            mine.time += [0.0, 0.5, 3.0][random.next(3)];
            let end = mine.texts[0].chars().count();
            if random.next(3) == 0 {
                let from = random.next(end + 1);
                select(&mine, from, (from + random.next(6)).min(end));
            }
            match random.next(6) {
                0 => mine.key(Key::Backspace, Modifiers::NONE),
                1 => mine.key(Key::Delete, COMMAND),
                2 => mine.key(Key::Enter, Modifiers::NONE),
                3 => mine.key(Key::Tab, Modifiers::SHIFT),
                4 => mine.events(vec![Event::Cut], Modifiers::NONE),
                _ => mine.events(vec![Event::Text("字x".into())], Modifiers::NONE),
            }
            texts.push(mine.texts[0].clone());
        }
        let last = mine.texts[0].clone();
        let end = Both::cursor(&mine.mine, mine.field.id);
        let mut at = texts.len();
        let mut count = 0;
        while mine.texts[0] != text || count == 0 {
            mine.key(Key::Z, COMMAND);
            // In the same order.
            at = texts[..at]
                .iter()
                .rposition(|text| *text == mine.texts[0])
                .unwrap();
            count += 1;
        }
        assert!(count > 100, "{count}");
        for step in 0..count {
            let modifiers = [COMMAND | Modifiers::SHIFT, COMMAND][step % 2];
            mine.key([Key::Z, Key::Y][step % 2], modifiers);
        }
        assert_eq!(mine.texts[0], last);
        // The rows were changed with it.
        let rows = mine.field.rows.as_ref().unwrap();
        assert_eq!(rows.galley().end().index, last.chars().count());
        let shown = Both::cursor(&mine.mine, mine.field.id);
        assert!(shown[0].index <= last.chars().count() && end[0].index <= last.chars().count());
    }

    #[test]
    fn composing_is_undone_at_once() {
        let mut mine = alone("ab", vec2(200.0, 100.0));
        select(&mine, 1, 1);
        for text in ["ㄓ", "ㄓㄨㄥ"] {
            mine.events(
                vec![Event::Ime(ImeEvent::Preedit(text.into()))],
                Modifiers::NONE,
            );
            // Thinking about it takes a while.
            mine.time += 5.0;
        }
        mine.events(
            vec![Event::Ime(ImeEvent::Commit("中".into()))],
            Modifiers::NONE,
        );
        assert_eq!(mine.texts[0], "a中b");
        mine.key(Key::Z, COMMAND);
        assert_eq!(mine.texts[0], "ab");
        mine.key(Key::Y, COMMAND);
        assert_eq!(mine.texts[0], "a中b");
    }

    #[test]
    fn lines_get_less_indentation() {
        let mut mine = alone("one\n\ttwo\n     three", vec2(200.0, 100.0));
        select(&mine, 6, 7);
        mine.key(Key::Tab, Modifiers::SHIFT);
        assert_eq!(mine.texts[0], "one\ntwo\n     three");
        let cursor = |mine: &Both| Both::cursor(&mine.mine, mine.field.id).map(|it| it.index);
        assert_eq!(cursor(&mine), [6, 5]);
        select(&mine, 9, 9);
        mine.key(Key::Tab, Modifiers::SHIFT);
        mine.key(Key::Tab, Modifiers::SHIFT);
        assert_eq!(mine.texts[0], "one\ntwo\n three");
        assert_eq!(cursor(&mine), [8, 8]);
    }

    /// The nodes that programs get which read the screen aloud.
    fn spoken(both: &mut Both) -> Vec<(egui::accesskit::NodeId, egui::accesskit::Node)> {
        both.mine.enable_accesskit();
        let (field, text) = (&mut both.field, &mut both.texts[0]);
        both.time += 0.02;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, both.size)),
            time: Some(both.time),
            ..RawInput::default()
        };
        let output = both.mine.run_ui(input, |ui| {
            let area = ScrollArea::both().auto_shrink(false).animated(false);
            area.show(ui, |ui| field.show(ui, text, &FONT, None));
        });
        output.platform_output.accesskit_update.unwrap().nodes
    }

    #[test]
    fn only_what_is_on_the_screen_is_read_aloud() {
        use egui::accesskit::{
            Action, ActionData, ActionRequest, Role, TextPosition, TextSelection,
        };
        let text: String = (0..5000).map(|line| format!("line {line}\n")).collect();
        let mut mine = alone(&text, vec2(200.0, 100.0));
        let place = text.find("line 3000").unwrap();
        select(&mine, place, place + 9);
        // Goes there.
        mine.key(Key::ArrowRight, Modifiers::NONE);
        select(&mine, place, place + 9);
        let nodes = spoken(&mut mine);
        assert!(nodes.len() < 30, "{}", nodes.len());
        let field = nodes
            .iter()
            .find(|(_, node)| node.role() == Role::MultilineTextInput);
        let (id, field) = field.unwrap();
        assert!(field.value().unwrap().contains("line 3000\n"));
        let selection = field.text_selection().unwrap();
        let row = |place: &TextPosition| {
            let row = nodes.iter().find(|(id, _)| *id == place.node).unwrap();
            row.1.value().unwrap().to_owned()
        };
        assert_eq!(row(&selection.anchor), "line 3000\n");
        let places = [&selection.anchor, &selection.focus].map(|place| place.character_index);
        assert_eq!(places, [0, 9]);

        // Such a program selects something else.
        let next = nodes
            .iter()
            .find(|(_, node)| node.value() == Some("line 3001\n"));
        let next = next.unwrap().0;
        let place = |character_index| TextPosition {
            node: next,
            character_index,
        };
        let request = ActionRequest {
            action: Action::SetTextSelection,
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node: *id,
            data: Some(ActionData::SetTextSelection(TextSelection {
                anchor: place(5),
                focus: place(9),
            })),
        };
        mine.events(
            vec![Event::AccessKitActionRequest(request)],
            Modifiers::NONE,
        );
        let cursor = Both::cursor(&mine.mine, mine.field.id).map(|cursor| cursor.index);
        assert_eq!(cursor.map(|at| &text[at..][..5]), ["\nline", "3001\n"]);
    }

    #[test]
    fn the_first_row_stays_when_the_window_gets_smaller() {
        let text: String = (0..900)
            .map(|line| format!("{line} {}\n", "word ".repeat(30)))
            .collect();
        let mut mine = alone(&text, vec2(400.0, 200.0));
        let at = text.find("\n500 ").unwrap() + 1;
        select(&mine, at, at);
        mine.key(Key::ArrowDown, Modifiers::NONE);
        // Otherwise the cursor stays where it can be seen.
        select(&mine, 0, 0);
        mine.size.x = 250.0;
        let offset = mine.views[0].0.y;
        let height = mine.field.rows.as_ref().unwrap().row_height();
        let rows = mine.field.rows.as_ref().unwrap();
        let first = rows.beginning_of((offset / height) as usize).char;
        mine.field.view = Some(View {
            offset,
            height: 200.0,
        });
        mine.events(Vec::new(), Modifiers::NONE);
        let offset = mine.field.offset.take().unwrap();
        let rows = mine.field.rows.as_ref().unwrap();
        let place = rows.beginning_of((offset / height) as usize);
        let next = rows.beginning_of(place.row + 1);
        assert!(place.char <= first && first < next.char);
    }
}
