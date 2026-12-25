//! The bars for looking for something in a file, and for going somewhere.

use super::{fields, icon_button, icon_button_at, pane::select_all};
use crate::{
    i18n::{fill, t},
    theme::palette,
    words::Words,
};
use egui::{Id, InputState, Key, Margin, Response, RichText, TextEdit, Ui, WidgetInfo, WidgetType};
use egui_phosphor::regular as icon;
use ferro_core::seek::Wanted;

/// What the user wants to do with the words in the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Next,
    Previous,
    Replace,
    ReplaceAll,
}

/// What there is to say about the last step.
pub enum Outcome {
    NotFound,
    Replaced(usize),
    Wrong(String),
}

pub struct FindBar {
    id: Id,
    pub words: String,
    /// Takes the place of the words.
    pub replacement: String,
    pub outcome: Option<Outcome>,
    /// Whether it takes a while.
    pub is_searching: bool,
    match_case: bool,
    is_regex: bool,
    is_hexadecimal: bool,
    is_open: bool,
    is_replacing: bool,
    is_new: bool,
}

impl FindBar {
    pub fn new(name: &str) -> Self {
        Self {
            id: Id::new(name),
            words: String::new(),
            replacement: String::new(),
            outcome: None,
            is_searching: false,
            match_case: false,
            is_regex: false,
            is_hexadecimal: false,
            is_open: false,
            is_replacing: false,
            is_new: false,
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

    /// The same, with a field for what takes the place of the words.
    pub fn open_replace(&mut self) {
        self.is_replacing = true;
        self.open();
    }

    /// Returns whether the bar was open.
    pub fn close(&mut self) -> bool {
        self.is_replacing = false;
        std::mem::take(&mut self.is_open)
    }

    pub fn height(&self) -> f32 {
        if self.is_replacing { 78.0 } else { 42.0 }
    }

    pub fn has_keyboard(&self, ui: &Ui) -> bool {
        self.is_open && ui.memory(|memory| memory.focused()) == Some(self.id)
    }

    /// What to look for in a text, if it is something.
    pub fn words(&mut self) -> Option<Words> {
        if self.words.is_empty() {
            return None;
        }
        let words = Words::new(&self.words, self.match_case, self.is_regex);
        self.check(words)
    }

    /// What to look for in the bytes of a file, if it is something.
    pub fn bytes(&mut self) -> Option<Wanted> {
        if self.words.is_empty() {
            return None;
        }
        if self.is_hexadecimal {
            let wanted = Wanted::hexadecimal(&self.words);
            if wanted.is_none() {
                self.outcome = Some(Outcome::Wrong(t().wrong_hexadecimal.into()));
            }
            return wanted;
        }
        if self.is_regex {
            let wanted = Wanted::regex(&self.words, self.match_case);
            return self.check(wanted);
        }
        Some(Wanted::text(&self.words, self.match_case))
    }

    fn check<T>(&mut self, result: Result<T, String>) -> Option<T> {
        let explain = |reason| Outcome::Wrong(fill(t().wrong_regex, &[&reason]));
        result
            .map_err(|reason| self.outcome = Some(explain(reason)))
            .ok()
    }

    /// `is_bytes` tells whether the bytes of a file are shown.
    pub fn show(&mut self, ui: &mut Ui, is_bytes: bool) -> Option<Step> {
        let mut step = None;
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.horizontal(|ui| {
            let is_new = std::mem::take(&mut self.is_new);
            let response = field(ui, self.id, &mut self.words, t().find, is_new);
            let mut is_changed = response.changed();
            if is_entered(ui, &response) {
                let is_backwards = ui.input(|input| input.modifiers.shift);
                step = Some(if is_backwards {
                    Step::Previous
                } else {
                    Step::Next
                });
            }
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let mut option = |ui: &mut Ui, on: &mut bool, sign: &str, label: &str| {
                    if icon_button_at(ui, sign, label, 28.0, *on).clicked() {
                        *on ^= true;
                        is_changed = true;
                    }
                };
                let is_hexadecimal = is_bytes && self.is_hexadecimal;
                ui.add_enabled_ui(!is_hexadecimal, |ui| {
                    option(ui, &mut self.match_case, icon::TEXT_AA, t().match_case);
                    option(ui, &mut self.is_regex, ".*", t().regular_expression);
                });
                if is_bytes {
                    option(ui, &mut self.is_hexadecimal, "0x", t().hexadecimal);
                }
            });
            if is_changed {
                self.outcome = None;
            }
            if icon_button(ui, icon::CARET_UP, t().previous, 28.0).clicked() {
                step = Some(Step::Previous);
            }
            if icon_button(ui, icon::CARET_DOWN, t().next, 28.0).clicked() {
                step = Some(Step::Next);
            }
            if self.is_searching {
                ui.spinner();
            }
            let p = palette(ui);
            let (text, color) = match &self.outcome {
                Some(Outcome::NotFound) => (t().not_found.to_owned(), p.danger),
                Some(Outcome::Wrong(reason)) => (reason.clone(), p.danger),
                Some(Outcome::Replaced(count)) => (fill(t().replaced, &[count]), p.dim),
                None => (String::new(), p.dim),
            };
            if !text.is_empty() {
                ui.label(RichText::new(text).color(color));
            }
            if icon_button(ui, icon::X, t().close, 28.0).clicked() {
                self.close();
            }
        });
        if self.is_replacing {
            ui.horizontal(|ui| {
                let id = self.id.with("replacement");
                let response = field(ui, id, &mut self.replacement, t().replace_by, false);
                if is_entered(ui, &response) {
                    step = Some(Step::Replace);
                }
                if ui.button(t().replace).clicked() {
                    step = Some(Step::Replace);
                }
                if ui.button(t().replace_all).clicked() {
                    step = Some(Step::ReplaceAll);
                }
            });
        }
        step
    }
}

/// Asks for a place in a file.
pub struct GoBar {
    id: Id,
    text: String,
    is_open: bool,
    is_new: bool,
}

impl GoBar {
    pub fn new(name: &str) -> Self {
        Self {
            id: Id::new(name),
            text: String::new(),
            is_open: false,
            is_new: false,
        }
    }

    pub fn is_open(&self) -> bool {
        self.is_open
    }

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

    /// Returns the place that the user wants to go to.
    pub fn show(&mut self, ui: &mut Ui, label: &str) -> Option<String> {
        let mut place = None;
        ui.horizontal(|ui| {
            let is_new = std::mem::take(&mut self.is_new);
            let response = field(ui, self.id, &mut self.text, label, is_new);
            let is_entered = is_entered(ui, &response);
            if icon_button(ui, icon::ARROW_RIGHT, t().go, 28.0).clicked() || is_entered {
                place = Some(self.text.trim().to_owned());
            }
            if icon_button(ui, icon::X, t().close, 28.0).clicked() {
                self.close();
            }
        });
        place
    }
}

/// A field for one line. If it is new, it gets the keyboard.
fn field(ui: &mut Ui, id: Id, text: &mut String, label: &str, is_new: bool) -> Response {
    let edit = TextEdit::singleline(text)
        .hint_text(label)
        .return_key(None)
        .margin(Margin::symmetric(8, 5))
        .desired_width(280.0);
    let response = fields::text(ui, id, edit).response.response;
    response.widget_info(|| WidgetInfo::labeled(WidgetType::TextEdit, true, label));
    if is_new {
        response.request_focus();
        select_all(ui, id, text);
    }
    response
}

/// Takes the key, so that nothing else gets it that has the keyboard afterwards.
fn is_entered(ui: &Ui, response: &Response) -> bool {
    let take = |input: &mut InputState| input.consume_key(input.modifiers, Key::Enter);
    response.has_focus() && ui.input_mut(take)
}
