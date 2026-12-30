//! Lets the user choose the program for a file or a folder.

use super::{
    complaint,
    dialogs::{Choice, buttons, field, window},
    line, note, primary_button, text_width,
};
use crate::{
    app::Act,
    background::Task,
    content, format,
    i18n::{fill, t},
    jobs::Program,
    programs::{Offer, Provider, Registered},
    theme::{self, palette},
};
use egui::{
    Align, Context, FontId, Id, Key, Modifiers, Rect, ScrollArea, Sense, Ui, WidgetInfo,
    WidgetType, vec2,
};
use ferro_core::{Location, encoding::is_binary};
use ferro_vfs::VfsError;
use std::sync::Arc;

const ROW: f32 = 28.0;

pub struct OpenWith {
    place: Location,
    /// Ends of names say nothing about the type of a file without one.
    name: String,
    programs: Arc<dyn Provider>,
    loading: Option<Task<Offer>>,
    offer: Offer,
    /// Whether the system has a dialog with even more programs.
    has_dialog: bool,
    asking: Option<Task<bool>>,
    /// Either words to look for or a command line.
    text: String,
    /// Index of a program in what is shown.
    cursor: usize,
    /// The cursor moved and must be visible.
    reveal: bool,
    always: bool,
    work: Option<Task<()>>,
    error: Option<VfsError>,
}

impl OpenWith {
    pub fn new(
        place: Location,
        is_folder: bool,
        programs: Arc<dyn Provider>,
        context: &Context,
    ) -> Self {
        let name = place.path.name().unwrap_or_default().to_owned();
        let (from, provider, file) = (place.clone(), programs.clone(), name.clone());
        let find = move |wish: &crate::background::Wish| {
            if is_folder {
                return Ok(provider.offer_for_folders());
            }
            let is_text = || {
                // Nobody has chosen to read the file yet.
                let entry = from.fs.stat(&from.path);
                if entry.is_ok_and(|entry| entry.online_only) {
                    return false;
                }
                let mut start = Vec::new();
                // The first part is enough.
                let result = content::read_start(&from, 4096, |data| {
                    start = data.to_vec();
                    !wish.is_gone()
                });
                result.is_ok() && !is_binary(&start)
            };
            Ok(provider.offer(&file, &is_text))
        };
        let provider = programs.clone();
        // Those of the systems are only for files.
        let ask = move || Ok(!is_folder && provider.has_dialog());
        Self {
            loading: Some(Task::start_with(context, find)),
            place,
            name,
            programs,
            offer: Offer::default(),
            has_dialog: false,
            asking: Some(Task::start(context, ask)),
            text: String::new(),
            cursor: 0,
            reveal: false,
            always: false,
            work: None,
            error: None,
        }
    }

    pub fn is_idle(&self) -> bool {
        self.is_ready() && self.asking.is_none()
    }

    fn is_ready(&self) -> bool {
        self.loading.is_none() && self.work.is_none()
    }

    /// The programs that have the words of the user in their names.
    fn shown(&self) -> Vec<Registered> {
        let words = self.text.trim().to_lowercase();
        let programs = self.offer.programs.iter();
        let programs = programs.filter(|program| program.name.to_lowercase().contains(&words));
        programs.cloned().collect()
    }

    pub fn show(&mut self, context: &Context, id: Id, is_new: bool, acts: &mut Vec<Act>) -> bool {
        if let Some(result) = self.asking.as_ref().and_then(Task::poll) {
            self.asking = None;
            self.has_dialog = result.unwrap_or(false);
        }
        if let Some(result) = self.loading.as_ref().and_then(Task::poll) {
            self.loading = None;
            match result {
                Ok(offer) => self.offer = offer,
                Err(error) => self.error = Some(error),
            }
        }
        let shown = self.shown();
        if let Some(result) = self.work.as_ref().and_then(Task::poll) {
            self.work = None;
            match result {
                Ok(()) => return self.open(&shown, acts),
                Err(error) => self.error = Some(error),
            }
        }
        let title = ferro_vfs::names::display(&self.name);
        let title = fill(t().open_with_title, &[&title]);
        let choice = window(context, id, 460.0, &title, |ui| {
            self.content(ui, id, is_new, &shown, acts)
        });
        match choice {
            Some(Choice::Leave) => false,
            None => true,
            Some(Choice::Go) => {
                let program = shown.get(self.cursor);
                let kind = self.offer.kind.clone().filter(|_| self.always);
                let (Some(program), Some(kind)) = (program, kind) else {
                    return self.open(&shown, acts);
                };
                let (program, programs) = (program.clone(), self.programs.clone());
                self.error = None;
                self.work = Some(Task::start(context, move || {
                    Ok(programs.make_usual(&kind, &program)?)
                }));
                true
            }
        }
    }

    /// Opens the file and closes the dialog.
    fn open(&self, shown: &[Registered], acts: &mut Vec<Act>) -> bool {
        let program = match shown.get(self.cursor) {
            Some(program) => Program::Registered(program.clone()),
            None => Program::Line(self.text.clone()),
        };
        acts.push(Act::OpenWith(self.place.clone(), program));
        false
    }

    fn content(
        &mut self,
        ui: &mut Ui,
        id: Id,
        is_new: bool,
        shown: &[Registered],
        acts: &mut Vec<Act>,
    ) -> Option<Choice> {
        let step = |ui: &Ui, key| ui.input_mut(|input| input.consume_key(Modifiers::NONE, key));
        let last = shown.len().saturating_sub(1);
        if step(ui, Key::ArrowDown) {
            self.cursor = (self.cursor + 1).min(last);
            self.reveal = true;
        }
        if step(ui, Key::ArrowUp) {
            self.cursor = self.cursor.saturating_sub(1);
            self.reveal = true;
        }
        let before = self.text.clone();
        let submitted = field(
            ui,
            id.with("text"),
            t().program_or_line,
            &mut self.text,
            is_new,
            None,
        );
        if self.text != before {
            self.cursor = 0;
            self.reveal = true;
            self.error = None;
        }
        let mut choice = self.list(ui, id, shown);
        let is_known = shown.get(self.cursor).is_some();
        let can_change = self.programs.can_change_usual() && self.offer.kind.is_some();
        if can_change {
            ui.add_enabled_ui(is_known, |ui| {
                ui.checkbox(&mut self.always, t().always_open_with)
            });
        }
        if let Some(error) = &self.error {
            complaint(ui, &format::error(error));
        }
        let is_possible = self.is_ready() && (is_known || !self.text.trim().is_empty());
        buttons(ui, |ui| {
            let go = ui.add_enabled_ui(is_possible, |ui| primary_button(ui, t().cmd_open, false));
            if go.inner.clicked() || (is_possible && submitted) {
                choice = Some(Choice::Go);
            }
            if ui.button(t().cancel).clicked() {
                choice = Some(Choice::Leave);
            }
            if self.has_dialog && ui.button(t().other_program).clicked() {
                acts.push(Act::OpenWith(self.place.clone(), Program::Ask));
                choice = Some(Choice::Leave);
            }
        });
        choice
    }

    /// The programs. A double click opens the file with one.
    fn list(&mut self, ui: &mut Ui, id: Id, shown: &[Registered]) -> Option<Choice> {
        let height = 8.0 * ROW;
        if shown.is_empty() {
            let size = vec2(ui.available_width(), height);
            let (area, _) = ui.allocate_exact_size(size, Sense::hover());
            let text = match (&self.loading, self.text.trim()) {
                (Some(_), _) => t().loading,
                (None, "") => t().no_programs,
                (None, _) => t().runs_this_line,
            };
            let font = FontId::proportional(13.0);
            line(ui, area, text, font, palette(ui).dim, Align::Center);
            return None;
        }
        let mut choice = None;
        ui.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::vertical()
            .id_salt(id.with("programs"))
            .max_height(height)
            .min_scrolled_height(height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (index, program) in shown.iter().enumerate() {
                    let is_first_other = !program.fits && (index == 0 || shown[index - 1].fits);
                    if is_first_other && index > 0 {
                        ui.add_space(6.0);
                        note(ui, t().other_programs);
                        ui.add_space(4.0);
                    }
                    let response = self.row(ui, program, index == self.cursor);
                    if response.clicked() {
                        self.cursor = index;
                    }
                    if response.double_clicked() {
                        choice = Some(Choice::Go);
                    }
                    if self.reveal && index == self.cursor {
                        response.scroll_to_me(None);
                    }
                }
            });
        self.reveal = false;
        ui.spacing_mut().item_spacing.y = 10.0;
        choice
    }

    fn row(&self, ui: &mut Ui, program: &Registered, is_chosen: bool) -> egui::Response {
        let p = palette(ui);
        let size = vec2(ui.available_width(), ROW);
        let (area, response) = ui.allocate_exact_size(size, Sense::click());
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::SelectableLabel, true, is_chosen, &program.name)
        });
        let fill = if is_chosen {
            p.accent_fill()
        } else if response.hovered() {
            p.hover
        } else {
            p.surface
        };
        if is_chosen || response.hovered() {
            ui.painter().rect_filled(area, theme::RADIUS as f32, fill);
        }
        let mut inner = area.shrink2(vec2(10.0, 0.0));
        if program.is_usual {
            let small = FontId::proportional(12.0);
            let width = text_width(ui, t().usual_program, small.clone());
            let (rest, end) = inner.split_left_right_at_x(inner.right() - width - 8.0);
            line(ui, end, t().usual_program, small, p.dim, Align::Max);
            inner = Rect::from_min_max(rest.min, rest.max);
        }
        let color = if is_chosen { p.accent_text } else { p.text };
        line(
            ui,
            inner,
            &program.name,
            FontId::proportional(13.5),
            color,
            Align::Min,
        );
        response
    }
}
