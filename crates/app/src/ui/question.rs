//! Questions of plugins, and the fields that they can have.

use super::{
    dialogs::{Leave, buttons, field_with, is_confirmed, window},
    dropdown, note, primary_button,
};
use crate::{i18n::t, questions::Asked, theme::palette};
use egui::{Context, Frame, Id, Margin, RichText, Ui};
use ferro_plugin::{Field, FieldKind, Question};
use std::collections::BTreeMap;

/// What the user decided.
pub enum Reply {
    Answer,
    Leave,
}

impl Leave for Reply {
    fn leave() -> Option<Self> {
        Some(Self::Leave)
    }
}

/// A question and what was filled in so far.
pub struct QuestionForm {
    asked: Asked,
    values: BTreeMap<String, String>,
    /// Whether the first field shall get the keyboard.
    wants_keyboard: bool,
}

impl QuestionForm {
    pub fn new(asked: Asked) -> Self {
        let fields = asked.question.fields.iter();
        let defaults = fields.map(|field| (field.key.clone(), field.default.clone()));
        Self {
            values: defaults.collect(),
            asked,
            wants_keyboard: true,
        }
    }

    pub fn question(&self) -> &Question {
        &self.asked.question
    }

    pub fn title(&self) -> &str {
        self.question().title.get(t().code)
    }

    pub fn values(&self) -> &BTreeMap<String, String> {
        &self.values
    }

    /// Lets the plugin go on.
    pub fn answer(&mut self) {
        self.asked.answer(std::mem::take(&mut self.values));
    }

    /// Draws everything but the title. `more` goes below the fields.
    pub fn contents(&mut self, ui: &mut Ui, id: Id, more: impl FnOnce(&mut Ui)) -> Option<Reply> {
        let mut take_keyboard = std::mem::take(&mut self.wants_keyboard);
        let question = &self.asked.question;
        let text = question.text.get(t().code);
        if !text.is_empty() {
            ui.label(text);
        }
        if !question.detail.is_empty() {
            to_compare(ui, None, &question.detail);
        }
        let mut submitted = false;
        for field in &question.fields {
            let value = self.values.entry(field.key.clone()).or_default();
            let id = id.with(("answer", &field.key));
            submitted |= input(ui, id, field, value, "", std::mem::take(&mut take_keyboard));
        }
        more(ui);
        // What could do harm is not done by pressing Enter once too often.
        submitted |= !question.is_risky && is_confirmed(ui);
        let accept = match question.accept.get(t().code) {
            "" => t().resume,
            text => text,
        };
        buttons(ui, |ui| {
            if primary_button(ui, accept, question.is_risky).clicked() || submitted {
                Some(Reply::Answer)
            } else if ui.button(t().cancel).clicked() {
                Some(Reply::Leave)
            } else {
                None
            }
        })
    }

    /// Draws a dialog of its own.
    pub fn show(&mut self, context: &Context, id: Id) -> Option<Reply> {
        let title = self.title().to_owned();
        window(context, id, 460.0, &title, |ui| {
            self.contents(ui, id, |_| {})
        })
    }
}

/// Something the user should compare letter by letter.
pub fn to_compare(ui: &mut Ui, explanation: Option<&str>, text: &str) {
    let frame = Frame::new().fill(palette(ui).raised).corner_radius(8);
    frame.inner_margin(Margin::same(12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        if let Some(explanation) = explanation {
            note(ui, explanation);
        }
        ui.label(RichText::new(text).monospace().size(11.5));
    });
}

/// Draws a field for any kind of value. Returns whether Enter was pressed in it.
pub fn input(
    ui: &mut Ui,
    id: Id,
    field: &Field,
    value: &mut String,
    hint: &str,
    take_keyboard: bool,
) -> bool {
    let label = field.label.get(t().code);
    match &field.kind {
        FieldKind::Password => field_with(ui, id, label, value, take_keyboard, None, |edit| {
            edit.password(true).hint_text(hint)
        }),
        FieldKind::Toggle => {
            let mut is_on = value == "true";
            ui.checkbox(&mut is_on, label);
            *value = is_on.to_string();
            false
        }
        FieldKind::Choice { options } => {
            let names = options.iter();
            let names = names.map(|option| (option.value.clone(), option.label.get(t().code)));
            dropdown(ui, id, label, value, names);
            false
        }
        FieldKind::Number => {
            let submitted = super::dialogs::field(ui, id, label, value, take_keyboard, None);
            value.retain(|character| character.is_ascii_digit());
            submitted
        }
        FieldKind::Text => super::dialogs::field(ui, id, label, value, take_keyboard, None),
    }
}
