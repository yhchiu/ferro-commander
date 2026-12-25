//! What is selected of a file: two places in it, no matter what is on the screen.

use crate::{
    background::Task,
    i18n::{fill, t},
    theme::palette,
    ui::bars::entry,
};
use egui::{
    Context, CursorIcon, Key, KeyboardShortcut, Modifiers, PointerButton, Popup, Pos2, Response,
    RichText, Ui,
};
use egui_phosphor::regular as icon;
use std::ops::Range;

/// Other programs stop for a long time when they get more text than this.
pub const MOST: u64 = 8 << 20;
/// How many rows are scrolled in a second for each point that the pointer is outside.
const SPEED: f32 = 1.5;

/// Where things are on the screen.
pub trait Places {
    /// The place that is next to the pointer.
    fn place(&self, pointer: Pos2) -> u64;
    /// What a double click selects.
    fn word(&self, pointer: Pos2) -> Range<u64>;
}

#[derive(Debug, Clone, Default)]
pub struct Selection {
    from: u64,
    /// Can be before the beginning.
    to: u64,
    /// The button was pressed here and is still down.
    is_held: bool,
    /// A place whose line is to be selected.
    line: Option<u64>,
    /// Scrolling less than a row.
    rest: f32,
}

impl Selection {
    pub fn range(&self) -> Range<u64> {
        self.from.min(self.to)..self.from.max(self.to)
    }

    pub fn set(&mut self, range: Range<u64>) {
        (self.from, self.to) = (range.start, range.end);
        self.line = None;
    }

    /// The place whose line should be selected with [`Self::set`], after three clicks.
    pub fn line(&self) -> Option<u64> {
        self.line
    }

    /// Whether the user begins to select something new.
    pub fn is_new(ui: &Ui, response: &Response) -> bool {
        let is_pressed = ui.input(|input| {
            let is_pressed = input.pointer.button_pressed(PointerButton::Primary);
            is_pressed && !input.modifiers.shift
        });
        is_pressed && is_here(response) && !Popup::is_any_open(ui.ctx())
    }

    /// Follows the mouse. Returns how far to scroll, sideways in points and down in rows.
    pub fn follow(&mut self, ui: &Ui, response: &Response, places: &impl Places) -> (f32, i64) {
        let (is_pressed, is_down, shift, time) = ui.input(|input| {
            let pointer = &input.pointer;
            (
                pointer.button_pressed(PointerButton::Primary),
                pointer.primary_down(),
                input.modifiers.shift,
                input.stable_dt.min(0.1),
            )
        });
        if response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::Text);
        }
        let Some(pointer) = response.interact_pointer_pos() else {
            self.is_held = false;
            return (0.0, 0);
        };
        let area = response.rect;
        let inside = |pointer: Pos2| area.shrink(1.0).clamp(pointer);
        // A click while a menu is open only closes it.
        if is_pressed && is_here(response) && !Popup::is_any_open(ui.ctx()) {
            let origin = ui.input(|input| input.pointer.press_origin());
            let place = places.place(inside(origin.unwrap_or(pointer)));
            if !shift {
                self.from = place;
            }
            self.to = place;
            self.line = None;
            self.is_held = true;
        }
        if !self.is_held {
            return (0.0, 0);
        }
        self.is_held = is_down;
        self.to = places.place(inside(pointer));
        if response.triple_clicked() {
            self.line = Some(self.to);
        } else if response.double_clicked() {
            self.set(places.word(inside(pointer)));
        }
        let outside = pointer - inside(pointer);
        if !is_down || area.contains(pointer) {
            self.rest = 0.0;
            return (0.0, 0);
        }
        ui.ctx().request_repaint();
        self.rest += outside.y * SPEED * time;
        let rows = self.rest.trunc();
        self.rest -= rows;
        (outside.x * 10.0 * time, rows as i64)
    }
}

/// Whether the main button is down on something, or was until just now.
fn is_here(response: &Response) -> bool {
    response.is_pointer_button_down_on() || response.clicked()
}

/// What is selected, to be copied.
pub enum Text {
    Here(String),
    /// Has to be read first.
    Loading(Task<String>),
}

/// Changes the clipboard.
pub fn put(context: &Context, text: &str) {
    // On Windows, a text ends at the first of them.
    context.copy_text(text.replace('\0', "\u{2400}"));
}

pub enum Choice {
    Copy,
    All,
}

pub fn too_much() -> String {
    fill(t().too_much_to_copy, &[&(MOST >> 20)])
}

/// The menu of a text. `selected` and `whole` are how much there would be to copy.
pub fn menu(response: &Response, selected: u64, whole: u64) -> Option<Choice> {
    let mut choice = None;
    response.context_menu(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        let mut item = |ui: &mut Ui, symbol, title, key, amount: u64, chosen| {
            let keys = KeyboardShortcut::new(Modifiers::COMMAND, key);
            let keys = ui.ctx().format_shortcut(&keys);
            let is_possible = (1..=MOST).contains(&amount);
            let shown = ui.add_enabled_ui(is_possible, |ui| entry(ui, symbol, title, &keys));
            if shown.inner.clicked() {
                choice = Some(chosen);
            }
        };
        let title = t().text_copy;
        item(ui, icon::COPY, title, Key::C, selected, Choice::Copy);
        ui.separator();
        let title = t().text_select_all;
        item(ui, icon::SELECTION_ALL, title, Key::A, whole, Choice::All);
        if selected.max(whole) > MOST {
            let reason = RichText::new(too_much()).size(12.0);
            ui.label(reason.color(palette(ui).dim));
        }
    });
    choice
}
