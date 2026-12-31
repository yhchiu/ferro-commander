//! Shows files that were not complete when the program ended suddenly.

use super::{
    Page, bars::close_button, complaint, files::file_icon, line, list::List, note, primary_button,
    trash::Columns,
};
use crate::{
    app::Act,
    background::Task,
    format,
    i18n::{fill, t},
    pane,
    theme::{self, palette},
    unfinished::{Found, Note, Notes},
};
use egui::{
    Align, CentralPanel, Context, Frame, Id, Key, Layout, Margin, Modifiers, Panel, Rect, RichText,
    Sense, Ui, WidgetInfo, WidgetType,
};
use egui_phosphor::regular as icon;
use ferro_core::jobs::Action;
use ferro_memory::Doing;
use ferro_vfs::{LocalFs, VfsError, names::display};
use std::sync::Arc;

pub struct UnfinishedPage {
    notes: Arc<Notes>,
    found: Found,
    work: Option<Task<Found>>,
    error: Option<VfsError>,
    list: List,
}

impl UnfinishedPage {
    pub fn new(notes: Arc<Notes>, found: Found) -> Self {
        // This page is all that happens about them.
        notes.forget(&found.on_servers);
        Self {
            notes,
            found,
            work: None,
            error: None,
            list: List::new("unfinished"),
        }
    }

    fn poll(&mut self, acts: &mut Vec<Act>) {
        let Some(result) = self.work.as_ref().and_then(Task::poll) else {
            return;
        };
        self.work = None;
        self.error = result.map(|found| self.found.files = found.files).err();
        if self.error.is_none() && self.found.is_empty() {
            acts.push(Act::ClosePage);
        }
        self.list.restart();
    }

    fn delete(&self, is_all: bool, acts: &mut Vec<Act>) {
        let chosen = self.list.chosen();
        let files = self.found.files.iter().enumerate();
        let files = files.filter(|(index, _)| is_all || chosen.contains(index));
        let items: Vec<_> = files
            .map(|(_, (note, _))| note.place.path.clone())
            .collect();
        if !items.is_empty() {
            let fs = Arc::new(LocalFs);
            acts.push(Act::Start(Action::Delete { fs, items }));
        }
    }

    /// The files stay, and nobody hears of them again.
    fn keep(&self, acts: &mut Vec<Act>) {
        let notes = self.found.files.iter().map(|(note, _)| note.clone());
        self.notes.forget(&notes.collect::<Vec<_>>());
        acts.push(Act::ClosePage);
    }

    fn keys(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let press = |ui: &mut Ui, key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        if press(ui, Key::Escape) || press(ui, Key::F10) {
            return acts.push(Act::ClosePage);
        }
        if !self.list.has_keyboard(ui) {
            return;
        }
        self.list.keys(ui, self.found.files.len());
        if press(ui, Key::Delete) || press(ui, Key::F8) {
            self.delete(false, acts);
        }
    }

    fn header(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        ui.horizontal_centered(|ui| {
            let symbol = RichText::new(icon::FILE_DASHED).size(18.0);
            ui.label(symbol.color(palette(ui).accent_text));
            ui.label(RichText::new(t().unfinished).font(theme::semibold(14.0)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if close_button(ui) {
                    acts.push(Act::ClosePage);
                }
                if self.work.is_some() {
                    ui.spinner();
                }
            });
        });
    }

    fn state(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_enabled_ui(!self.found.files.is_empty(), |ui| {
                if primary_button(ui, t().delete_all, false).clicked() {
                    self.delete(true, acts);
                }
                if ui.button(t().cmd_delete).clicked() {
                    self.delete(false, acts);
                }
                if ui.button(t().keep_them).clicked() {
                    self.keep(acts);
                }
            });
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                if let Some(error) = &self.error {
                    complaint(ui, &format::error(error));
                } else if !self.found.files.is_empty() {
                    let bytes = self.found.files.iter().map(|(_, entry)| entry.size).sum();
                    let count = self.found.files.len();
                    let text = match count {
                        1 => t().one_item.to_owned(),
                        _ => fill(t().items, &[&count]),
                    };
                    note(ui, format!("{text}, {}", format::size(bytes)));
                }
            });
        });
    }

    /// Names what may be on servers.
    fn servers(&self, ui: &mut Ui) {
        const MOST: usize = 5;
        let places = &self.found.on_servers;
        note(ui, t().unfinished_on_servers);
        let name = |note: &Note| {
            let server = note.place.server.as_deref().unwrap_or_default();
            format!("{server}{}", display(&note.place.path.to_string()))
        };
        for place in places.iter().take(MOST) {
            ui.label(name(place));
        }
        if places.len() > MOST {
            let rest = places[MOST..].iter().map(name).collect::<Vec<_>>();
            let more = fill(t().and_more, &[&rest.len()]);
            ui.label(more).on_hover_text(rest.join("\n"));
        }
    }

    fn row(&self, list: &mut List, ui: &mut Ui, area: Rect, row: usize, acts: &mut Vec<Act>) {
        let p = palette(ui);
        let (note, entry) = &self.found.files[row];
        let response = ui.interact(area, Id::new(("unfinished", row)), Sense::click());
        list.draw_row(ui, area, row, &response);
        let name = display(note.target.name().unwrap_or_default());
        let folder = pane::local(note.target.parent().unwrap_or_default());
        let folder_name = format::location(&folder);
        let is_chosen = list.chosen().contains(&row);
        let label = format!("{name}, {folder_name}");
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::SelectableLabel, true, is_chosen, &label)
        });
        let columns = Columns::new(area);
        file_icon(ui, columns.icon, entry, || None);
        let write = |area, text: &str, color, align| {
            line(ui, area, text, Columns::font(), color, align);
        };
        write(columns.name, &name, p.text, Align::Min);
        write(columns.folder, &folder_name, p.dim, Align::Min);
        write(columns.size, &format::size(entry.size), p.dim, Align::Max);
        if let Some(time) = entry.modified {
            write(columns.time, &format::time(time), p.dim, Align::Max);
        }
        // That is what the file is called.
        let place = format::location(&pane::local(note.place.path.clone()));
        let response = response.on_hover_text(place);
        if response.clicked() {
            list.click(ui, row, false);
        }
        if response.double_clicked() {
            acts.push(Act::ClosePage);
            acts.push(Act::GoHere(folder));
        }
    }
}

impl Page for UnfinishedPage {
    fn show(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        self.poll(acts);
        self.keys(ui, acts);
        let frame = |vertical: i8| Frame::new().inner_margin(Margin::symmetric(14, vertical));
        Panel::top("unfinished-header")
            .exact_size(44.0)
            .frame(frame(4))
            .show_inside(ui, |ui| self.header(ui, acts));
        if !self.found.files.is_empty() {
            Panel::top("unfinished-note")
                .frame(frame(4))
                .show_separator_line(false)
                .show_inside(ui, |ui| note(ui, t().unfinished_note));
        }
        Panel::bottom("unfinished-status")
            .exact_size(42.0)
            .frame(frame(4))
            .show_inside(ui, |ui| self.state(ui, acts));
        if !self.found.on_servers.is_empty() {
            Panel::bottom("unfinished-servers")
                .frame(frame(8))
                .show_inside(ui, |ui| self.servers(ui));
        }
        CentralPanel::default()
            .frame(frame(8))
            .show_inside(ui, |ui| {
                let mut list = std::mem::replace(&mut self.list, List::new("unfinished"));
                let count = self.found.files.len();
                let empty = self.work.is_none().then_some(t().unfinished_none_here);
                list.show(ui, t().unfinished, empty, count, |list, ui, area, row| {
                    self.row(list, ui, area, row, acts);
                });
                self.list = list;
            });
    }

    fn doing(&self) -> Doing {
        Doing::Files
    }

    fn is_idle(&self) -> bool {
        self.work.is_none()
    }

    fn job_ended(&mut self, action: &Action, context: &Context) {
        if matches!(action, Action::Delete { .. }) {
            let notes = self.notes.clone();
            self.work = Some(Task::start(context, move || Ok(notes.look())));
        }
    }
}
