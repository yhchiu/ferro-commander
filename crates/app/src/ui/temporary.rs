//! The settings for temporary files, and what is known about them.

use super::{complaint, dialogs::field_with_hint, fields, note};
use crate::{
    background::Task,
    format,
    i18n::{fill, t},
    settings::Settings,
};
use egui::{DragValue, Id, Ui};
use ferro_temporary::{Choice, State, Store};
use ferro_vfs::Result;
use std::{sync::Arc, time::Duration};

/// How often somebody looks at the folder, in seconds.
const OFTEN: f64 = 1.0;

/// What is known about the folder. It can be on a server that does not answer, so somebody
/// else looks at it.
#[derive(Default)]
pub struct Look {
    task: Option<Task<State>>,
    state: Option<Result<State>>,
    /// The settings that this is about, and when somebody looked, in the time of the window.
    last: Option<(Choice, f64)>,
}

impl Look {
    fn update(&mut self, ui: &Ui, choice: Choice, store: &Arc<Store>) {
        if let Some(state) = self.task.as_ref().and_then(Task::poll) {
            self.state = Some(state);
            self.task = None;
        }
        let now = ui.input(|input| input.time);
        let is_due = self
            .last
            .as_ref()
            .is_none_or(|(old, at)| *old != choice || now - at >= OFTEN);
        if is_due && self.task.is_none() {
            // The settings take effect only after this frame.
            store.choose(choice.clone());
            self.last = Some((choice, now));
            let store = store.clone();
            self.task = Some(Task::start(ui.ctx(), move || store.state()));
        }
        ui.ctx()
            .request_repaint_after(Duration::from_secs_f64(OFTEN));
    }
}

pub fn show(ui: &mut Ui, id: Id, look: &mut Look, settings: &mut Settings, store: &Arc<Store>) {
    note(ui, t().temporary_note);
    ui.scope(|ui| {
        ui.set_max_width(ui.available_width().min(super::settings::FIELD));
        let usual = store.usual().display().to_string();
        let folder = &mut settings.temporary_folder;
        field_with_hint(
            ui,
            id.with("temporary"),
            t().temporary_folder,
            folder,
            &usual,
        );
    });
    look.update(ui, settings.temporary(), store);
    match &look.state {
        None => {}
        Some(Err(error)) => complaint(ui, &format::error(error)),
        Some(Ok(state)) => {
            let folder = state.folder.display();
            if state.is_other {
                complaint(ui, &fill(t().temporary_other, &[&folder]));
            } else {
                note(ui, fill(t().temporary_place, &[&folder]));
            }
            let sizes = [state.used, state.free, state.kept].map(format::size);
            note(
                ui,
                fill(t().temporary_use, &[&sizes[0], &sizes[1], &sizes[2]]),
            );
            if state.is_memory {
                note(ui, t().temporary_memory);
            }
        }
    }
    ui.horizontal_wrapped(|ui| {
        let has_limit = ui.checkbox(&mut settings.limit_temporary, t().temporary_limit);
        let limit = DragValue::new(&mut settings.temporary_limit)
            .range(0..=100_000_000)
            .suffix(" MB");
        let number = |ui: &mut Ui| fields::number(ui, limit);
        ui.add_enabled(settings.limit_temporary, number)
            .labelled_by(has_limit.id);
    });
    ui.add_space(12.0);
    note(ui, t().copying_note);
    ui.horizontal_wrapped(|ui| {
        let asks = ui.checkbox(&mut settings.ask_before_copying, t().ask_before_copying);
        let large = DragValue::new(&mut settings.large_copy)
            .range(0..=100_000_000)
            .suffix(" MB");
        let number = |ui: &mut Ui| fields::number(ui, large);
        ui.add_enabled(settings.ask_before_copying, number)
            .labelled_by(asks.id);
    });
}
