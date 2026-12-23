//! The bar for looking for words in a file.

use super::{icon_button, pane::select_all};
use crate::{i18n::t, theme::palette};
use egui::{Id, Key, Margin, RichText, TextEdit, Ui, WidgetInfo, WidgetType};
use egui_phosphor::regular as icon;

pub struct FindBar {
    id: Id,
    pub words: String,
    is_open: bool,
    is_new: bool,
    pub not_found: bool,
}

impl FindBar {
    pub fn new(name: &str) -> Self {
        Self {
            id: Id::new(name),
            words: String::new(),
            is_open: false,
            is_new: false,
            not_found: false,
        }
    }

    pub fn is_open(&self) -> bool {
        self.is_open
    }

    /// Shows the bar and puts the keyboard into it.
    pub fn open(&mut self) {
        self.is_open = true;
        self.is_new = true;
    }

    /// Returns whether the bar was open.
    pub fn close(&mut self) -> bool {
        std::mem::take(&mut self.is_open)
    }

    pub fn has_keyboard(&self, ui: &Ui) -> bool {
        self.is_open && ui.memory(|memory| memory.focused()) == Some(self.id)
    }

    /// Returns whether to look for the next place, and whether backwards.
    pub fn show(&mut self, ui: &mut Ui) -> Option<bool> {
        let mut step = None;
        ui.horizontal(|ui| {
            let edit = TextEdit::singleline(&mut self.words)
                .id(self.id)
                .hint_text(t().find)
                .return_key(None)
                .margin(Margin::symmetric(8, 5))
                .desired_width(280.0);
            let response = ui.add(edit);
            response.widget_info(|| WidgetInfo::labeled(WidgetType::TextEdit, true, t().find));
            if std::mem::take(&mut self.is_new) {
                response.request_focus();
                select_all(ui, self.id, &self.words);
            }
            if response.changed() {
                self.not_found = false;
            }
            if response.has_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
                step = Some(ui.input(|input| input.modifiers.shift));
            }
            if icon_button(ui, icon::CARET_UP, t().previous, 28.0).clicked() {
                step = Some(true);
            }
            if icon_button(ui, icon::CARET_DOWN, t().next, 28.0).clicked() {
                step = Some(false);
            }
            if self.not_found {
                ui.label(RichText::new(t().not_found).color(palette(ui).danger));
            }
            if icon_button(ui, icon::X, t().close, 28.0).clicked() {
                self.is_open = false;
            }
        });
        step
    }
}
