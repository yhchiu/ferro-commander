//! Asks for the password of a drive.

use super::{
    complaint,
    dialogs::{Choice, field_with, footer, window},
    note,
    sidebar::drive_name,
};
use crate::{
    app::Act,
    drives::Drive,
    i18n::{fill, t},
};
use egui::{Context, Id};

pub struct UnlockForm {
    drive: Drive,
    password: String,
    /// Whether another password was tried before.
    was_wrong: bool,
}

impl UnlockForm {
    pub fn new(drive: Drive, was_wrong: bool) -> Self {
        Self {
            drive,
            password: String::new(),
            was_wrong,
        }
    }

    /// Draws the dialog. Returns whether it stays.
    pub fn show(&mut self, context: &Context, id: Id, is_new: bool, acts: &mut Vec<Act>) -> bool {
        let title = fill(t().unlock_title, &[&drive_name(&self.drive)]);
        let choice = window(context, id, 420.0, &title, |ui| {
            let (field_id, password) = (id.with("password"), &mut self.password);
            let submitted =
                field_with(ui, field_id, t().password, password, is_new, None, |edit| {
                    edit.password(true)
                });
            if self.was_wrong && self.password.is_empty() {
                complaint(ui, t().wrong_password);
            } else {
                note(ui, t().lock_note);
            }
            let is_valid = !self.password.is_empty();
            footer(ui, t().unlock, false, is_valid, false, submitted)
        });
        if choice == Some(Choice::Go) {
            let password = std::mem::take(&mut self.password);
            acts.push(Act::Unlock(self.drive.clone(), password));
        }
        choice.is_none()
    }
}
