//! Shows what is in the trash, and gets it back.

use super::{
    Page,
    bars::close_button,
    complaint,
    dialogs::{Choice, describe, footer, name_list, window},
    files::file_icon,
    icon_button, line,
    list::List,
    note, primary_button,
    viewer::Series,
};
use crate::{
    app::Act,
    background::Task,
    format,
    i18n::{fill, t},
    pane,
    theme::{self, palette},
};
use egui::{
    Align, CentralPanel, Context, FontId, Frame, Id, Key, Layout, Margin, Modifiers, Panel, Rect,
    RichText, Sense, Ui, WidgetInfo, WidgetType, pos2, vec2,
};
use egui_phosphor::regular as icon;
use ferro_core::{
    jobs::Action,
    trash::{self, Trashed},
};
use ferro_memory::Doing;
use ferro_vfs::{Kind, VfsError, names::display};
use std::cmp::Reverse;

pub struct TrashPage {
    /// The latest come first.
    items: Vec<Trashed>,
    work: Option<Task<Vec<Trashed>>>,
    error: Option<VfsError>,
    list: List,
}

impl TrashPage {
    pub fn new(context: &Context) -> Self {
        let mut page = Self {
            items: Vec::new(),
            work: None,
            error: None,
            list: List::new("trash"),
        };
        page.load(context);
        page
    }

    fn load(&mut self, context: &Context) {
        self.work = Some(Task::start(context, || {
            let mut items = trash::list()?;
            items.sort_by(|a, b| {
                let key = |item: &Trashed| (Reverse(item.deleted), item.original.clone());
                key(a).cmp(&key(b))
            });
            Ok(items)
        }));
    }

    fn poll(&mut self) {
        let Some(result) = self.work.as_ref().and_then(Task::poll) else {
            return;
        };
        self.work = None;
        self.error = result.map(|items| self.items = items).err();
        let last = self.items.len().saturating_sub(1);
        self.list.cursor = self.list.cursor.min(last);
        self.list.anchor = self.list.anchor.min(last);
    }

    fn chosen(&self) -> Vec<Trashed> {
        let chosen = self.list.chosen();
        chosen
            .filter_map(|row| self.items.get(row).cloned())
            .collect()
    }

    fn restore(&self, acts: &mut Vec<Act>) {
        let items = self.chosen();
        if !items.is_empty() {
            acts.push(Act::Start(Action::Restore(items)));
        }
    }

    fn ask_purge(&self, is_all: bool, acts: &mut Vec<Act>) {
        let items = if is_all {
            self.items.clone()
        } else {
            self.chosen()
        };
        if !items.is_empty() {
            acts.push(Act::AskPurge(PurgeForm { items, is_all }));
        }
    }

    fn keys(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        if egui::Popup::is_any_open(ui.ctx()) {
            return;
        }
        let press =
            |ui: &mut Ui, modifiers, key| ui.input_mut(|input| input.consume_key(modifiers, key));
        if press(ui, Modifiers::NONE, Key::Escape) || press(ui, Modifiers::NONE, Key::F10) {
            return acts.push(Act::ClosePage);
        }
        if press(ui, Modifiers::COMMAND, Key::R) {
            self.load(&ui.ctx().clone());
        }
        if !self.list.has_keyboard(ui) {
            return;
        }
        self.list.keys(ui, self.items.len());
        if press(ui, Modifiers::COMMAND, Key::A) {
            (self.list.anchor, self.list.cursor) = (0, self.items.len().saturating_sub(1));
        }
        if press(ui, Modifiers::NONE, Key::Enter) {
            self.restore(acts);
        }
        if press(ui, Modifiers::NONE, Key::Delete) || press(ui, Modifiers::NONE, Key::F8) {
            self.ask_purge(false, acts);
        }
        if press(ui, Modifiers::NONE, Key::F3) {
            acts.extend(self.view(self.list.cursor));
        }
    }

    /// Shows a file, so that the user can see whether it is the right one.
    fn view(&self, row: usize) -> Option<Act> {
        let item = self.items.get(row)?;
        let place = pane::local(item.place.clone());
        (item.entry.kind == Kind::File)
            .then(|| Act::View(Series::new(vec![(place, item.entry.clone())], 0)))
    }

    fn header(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        ui.horizontal_centered(|ui| {
            let symbol = RichText::new(icon::TRASH).size(18.0);
            ui.label(symbol.color(palette(ui).accent_text));
            ui.label(RichText::new(t().trash).font(theme::semibold(14.0)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if close_button(ui) {
                    acts.push(Act::ClosePage);
                }
                if icon_button(ui, icon::ARROW_CLOCKWISE, t().cmd_refresh, 28.0).clicked() {
                    self.load(&ui.ctx().clone());
                }
                if self.work.is_some() {
                    ui.spinner();
                }
            });
        });
    }

    fn state(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_enabled_ui(!self.items.is_empty(), |ui| {
                if primary_button(ui, t().restore, false).clicked() {
                    self.restore(acts);
                }
                if ui.button(t().cmd_delete).clicked() {
                    self.ask_purge(false, acts);
                }
                if ui.button(t().empty_trash).clicked() {
                    self.ask_purge(true, acts);
                }
            });
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                if let Some(error) = &self.error {
                    complaint(ui, &format::error(error));
                } else if !self.items.is_empty() {
                    let text = match self.items.len() {
                        1 => t().one_item.to_owned(),
                        count => fill(t().items, &[&count]),
                    };
                    note(ui, text);
                }
            });
        });
    }

    fn row(&self, list: &mut List, ui: &mut Ui, area: Rect, row: usize, acts: &mut Vec<Act>) {
        let p = palette(ui);
        let item = &self.items[row];
        let response = ui.interact(area, Id::new(("trashed", row)), Sense::click());
        list.draw_row(ui, area, row, &response);
        let name = display(&item.entry.name);
        let folder = item.original.parent().unwrap_or_default();
        let folder = format::location(&pane::local(folder));
        let is_chosen = list.chosen().contains(&row);
        let label = format!("{name}, {folder}");
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::SelectableLabel, true, is_chosen, &label)
        });
        let columns = Columns::new(area);
        // Files have other names there.
        file_icon(ui, columns.icon, &item.entry, || None);
        let write = |area, text: &str, color, align| {
            line(ui, area, text, Columns::font(), color, align);
        };
        write(columns.name, &name, p.text, Align::Min);
        write(columns.folder, &folder, p.dim, Align::Min);
        if item.entry.kind == Kind::File {
            let size = format::size(item.entry.size);
            write(columns.size, &size, p.dim, Align::Max);
        }
        if let Some(time) = item.deleted {
            write(columns.time, &format::time(time), p.dim, Align::Max);
        }
        if response.clicked() {
            list.click(ui, row, false);
        }
        if response.double_clicked() {
            acts.extend(self.view(row));
        }
    }
}

/// Where the parts of a row are that tells about a file and its folder.
pub struct Columns {
    pub icon: Rect,
    pub name: Rect,
    pub folder: Rect,
    pub size: Rect,
    pub time: Rect,
}

impl Columns {
    pub fn new(row: Rect) -> Self {
        let (left, right) = (row.left() + 10.0, row.right() - 10.0);
        let part = |from: f32, to: f32| Rect::from_x_y_ranges(from..=to, row.y_range());
        let middle = left + 26.0 + (right - left - 26.0 - 230.0) * 0.42;
        Self {
            icon: Rect::from_min_size(pos2(left, row.top()), vec2(18.0, row.height())),
            name: part(left + 26.0, middle - 12.0),
            folder: part(middle, right - 230.0),
            size: part(right - 218.0, right - 138.0),
            time: part(right - 126.0, right),
        }
    }

    pub fn font() -> FontId {
        FontId::proportional(13.0)
    }
}

impl Page for TrashPage {
    fn show(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        self.poll();
        self.keys(ui, acts);
        let frame = |vertical: i8| Frame::new().inner_margin(Margin::symmetric(14, vertical));
        Panel::top("trash-header")
            .exact_size(44.0)
            .frame(frame(4))
            .show_inside(ui, |ui| self.header(ui, acts));
        Panel::bottom("trash-status")
            .exact_size(42.0)
            .frame(frame(4))
            .show_inside(ui, |ui| self.state(ui, acts));
        CentralPanel::default()
            .frame(frame(8))
            .show_inside(ui, |ui| {
                let is_known = self.work.is_none() && self.error.is_none();
                let empty = is_known.then(|| t().trash_is_empty);
                let mut list = std::mem::replace(&mut self.list, List::new("trash"));
                list.show(
                    ui,
                    t().trash,
                    empty,
                    self.items.len(),
                    |list, ui, area, row| {
                        self.row(list, ui, area, row, acts);
                    },
                );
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
        if matches!(
            action,
            Action::Trash { .. } | Action::Restore(_) | Action::Purge(_)
        ) {
            self.load(context);
        }
    }
}

/// Asks before something in the trash is deleted for good.
pub struct PurgeForm {
    items: Vec<Trashed>,
    is_all: bool,
}

impl PurgeForm {
    /// Draws the dialog. Returns whether it stays.
    pub fn show(&mut self, context: &Context, id: Id, is_new: bool, acts: &mut Vec<Act>) -> bool {
        let names = self.items.iter().map(|item| display(&item.entry.name));
        let names: Vec<_> = names.map(|name| name.into_owned()).collect();
        let title = if self.is_all {
            t().empty_trash_title.to_owned()
        } else {
            fill(t().delete_title, &[&describe(&names)])
        };
        let choice = window(context, id, 460.0, &title, |ui| {
            name_list(ui, &names);
            note(ui, t().delete_note);
            footer(ui, t().delete, true, true, is_new, false)
        });
        if choice == Some(Choice::Go) {
            let items = std::mem::take(&mut self.items);
            acts.push(Act::Start(Action::Purge(items)));
        }
        choice.is_none()
    }
}
