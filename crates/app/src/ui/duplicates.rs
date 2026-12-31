//! Finds files that are there more than once, and marks those that are too many.

use super::{
    Page,
    bars::close_button,
    complaint,
    dialogs::{field, field_with_hint},
    files::file_icon,
    header::form_row,
    line,
    list::List,
    note, online, primary_button,
};
use crate::{
    app::Act,
    format,
    i18n::{fill, t},
    theme::{self, palette},
    ui::viewer::Series,
};
use egui::{
    Align, CentralPanel, Context, FontId, Frame, Id, Key, KeyboardShortcut, Label, Layout, Margin,
    Modifiers, Panel, Rect, RichText, Sense, Ui, WidgetInfo, WidgetType, pos2, vec2,
};
use egui_phosphor::regular as icon;
use ferro_core::{
    Location,
    duplicates::{Copy, Group, Query, Search, Status},
    pattern::{Names, Pattern},
};
use ferro_memory::Doing;
use ferro_vfs::VPath;
use std::{cmp::Reverse, collections::HashSet, time::Duration};

/// What the user filled in.
struct Form {
    name: String,
    skip: String,
    min_size: String,
    same_name: bool,
    by_content: bool,
    hidden: bool,
}

/// What a row of the list is about.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Row {
    Group(usize),
    /// A file, by its group and its place in that.
    Copy(usize, usize),
}

/// Which one of several copies stays.
#[derive(Clone, Copy)]
enum Keep {
    Newest,
    Oldest,
    /// The one in the first folder.
    First,
}

pub struct DuplicatesPage {
    place: Location,
    form: Form,
    search: Option<Search>,
    status: Status,
    groups: Vec<Group>,
    rows: Vec<Row>,
    marked: HashSet<VPath>,
    list: List,
    is_new: bool,
}

impl DuplicatesPage {
    pub fn new(place: Location, hidden: bool) -> Self {
        Self {
            place,
            form: Form {
                name: String::new(),
                skip: String::new(),
                min_size: String::new(),
                same_name: false,
                by_content: true,
                hidden,
            },
            search: None,
            status: Status::default(),
            groups: Vec::new(),
            rows: Vec::new(),
            marked: HashSet::new(),
            list: List::new("duplicates"),
            is_new: true,
        }
    }

    /// What to look for, unless the form makes no sense.
    fn query(&self) -> Option<Query> {
        let min_size = match self.form.min_size.trim() {
            "" => None,
            text => Some(format::parse_size(text)?),
        };
        Some(Query {
            name: Pattern::new(&self.form.name),
            min_size,
            skip_hidden: !self.form.hidden,
            skip: Names::new(&self.form.skip),
            same_name: self.form.same_name,
            size_only: !self.form.by_content,
        })
    }

    fn start(&mut self, context: &Context) {
        let Some(query) = self.query() else { return };
        self.groups.clear();
        self.rows.clear();
        self.marked.clear();
        self.status = Status::default();
        self.list.restart();
        let repaint = context.clone();
        let notify = move || repaint.request_repaint();
        self.search = Some(Search::start(self.place.clone(), query, notify));
    }

    /// Ends the search. What was found stays.
    fn stop(&mut self) -> bool {
        let Some(search) = self.search.take() else {
            return false;
        };
        self.add(search.take());
        self.status.over = true;
        true
    }

    fn add(&mut self, groups: Vec<Group>) {
        for group in groups {
            let index = self.groups.len();
            self.rows.push(Row::Group(index));
            let copies = 0..group.copies.len();
            self.rows.extend(copies.map(|copy| Row::Copy(index, copy)));
            self.groups.push(group);
        }
    }

    fn poll(&mut self, context: &Context) {
        let Some(search) = &self.search else { return };
        // The status comes first: once the search is over, nothing is added.
        self.status = search.status();
        let found = search.take();
        self.add(found);
        if self.status.over {
            self.search = None;
        } else {
            context.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn copy(&self, row: usize) -> Option<&Copy> {
        match *self.rows.get(row)? {
            Row::Group(_) => None,
            Row::Copy(group, copy) => self.groups.get(group)?.copies.get(copy),
        }
    }

    /// Marks all files but one of every group.
    fn mark(&mut self, keep: Keep) {
        self.marked.clear();
        for Group { copies, .. } in &self.groups {
            let files = copies.iter().enumerate();
            let kept = match keep {
                Keep::First => Some(0),
                Keep::Newest => {
                    let newest = files.max_by_key(|(at, copy)| (copy.entry.modified, Reverse(*at)));
                    newest.map(|(at, _)| at)
                }
                Keep::Oldest => {
                    let is_unknown = |copy: &Copy| copy.entry.modified.is_none();
                    let oldest =
                        files.min_by_key(|(_, copy)| (is_unknown(copy), copy.entry.modified));
                    oldest.map(|(at, _)| at)
                }
            };
            let others = copies.iter().enumerate();
            let others = others.filter(|(at, _)| Some(*at) != kept);
            self.marked
                .extend(others.map(|(_, copy)| copy.path.clone()));
        }
    }

    /// Marks the chosen files, or removes their marks if all of them have one.
    fn toggle(&mut self, list: &List) {
        let chosen = list.chosen().filter_map(|row| self.copy(row));
        let chosen: Vec<_> = chosen.map(|copy| copy.path.clone()).collect();
        if chosen.iter().all(|path| self.marked.contains(path)) {
            for path in chosen {
                self.marked.remove(&path);
            }
        } else {
            self.marked.extend(chosen);
        }
    }

    fn keys(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        if egui::Popup::is_any_open(ui.ctx()) {
            return;
        }
        let press =
            |ui: &mut Ui, modifiers, key| ui.input_mut(|input| input.consume_key(modifiers, key));
        if press(ui, Modifiers::NONE, Key::Escape) {
            if !self.stop() {
                acts.push(Act::ClosePage);
            }
            return;
        }
        if press(ui, Modifiers::NONE, Key::F10) {
            acts.push(Act::ClosePage);
        }
        if press(ui, Modifiers::COMMAND, Key::Enter) {
            return self.send(acts);
        }
        if press(ui, Modifiers::NONE, Key::F3) {
            acts.extend(self.view(self.list.cursor));
        }
        if !self.list.has_keyboard(ui) {
            // Arrows lead from the fields into the list.
            if !self.rows.is_empty() && press(ui, Modifiers::NONE, Key::ArrowDown) {
                self.list.take_keyboard(ui);
            }
            return;
        }
        self.list.keys(ui, self.rows.len());
        if press(ui, Modifiers::NONE, Key::Space) {
            let list = std::mem::replace(&mut self.list, List::new("duplicates"));
            self.toggle(&list);
            self.list = list;
            if self.list.cursor == self.list.anchor && self.list.cursor + 1 < self.rows.len() {
                self.list.go_to(self.list.cursor + 1);
            }
        }
        if press(ui, Modifiers::NONE, Key::Enter) {
            self.go_to(self.list.cursor, acts);
        }
    }

    /// Shows a file, and the others that are the same.
    fn view(&self, row: usize) -> Option<Act> {
        let Row::Copy(group, copy) = *self.rows.get(row)? else {
            return None;
        };
        let files = self.groups[group].copies.iter().map(|copy| {
            let place = Location::new(self.place.fs.clone(), copy.path.clone());
            (place, copy.entry.clone())
        });
        Some(Act::View(Series::new(files.collect(), copy)))
    }

    fn go_to(&self, row: usize, acts: &mut Vec<Act>) {
        if let Some(copy) = self.copy(row)
            && let Some(folder) = copy.path.parent()
        {
            let folder = Location::new(self.place.fs.clone(), folder);
            acts.push(Act::ShowFile(folder, copy.entry.name.clone()));
        }
    }

    /// Shows all files in the pane, where everything can be done with the marked ones.
    fn send(&mut self, acts: &mut Vec<Act>) {
        self.stop();
        if self.groups.is_empty() {
            return;
        }
        let copies = self.groups.iter().flat_map(|group| &group.copies);
        let places = copies.map(|copy| copy.path.clone()).collect();
        let marked = std::mem::take(&mut self.marked);
        acts.push(Act::ShowPlaces(self.place.clone(), places, marked));
    }

    fn header(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        ui.horizontal_centered(|ui| {
            let p = palette(ui);
            let symbol = RichText::new(icon::COPY_SIMPLE).size(18.0);
            ui.label(symbol.color(p.accent_text));
            ui.label(RichText::new(t().duplicates_title).font(theme::semibold(14.0)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if close_button(ui) {
                    acts.push(Act::ClosePage);
                }
                ui.add_space(8.0);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let place = RichText::new(format::location(&self.place));
                    ui.add(Label::new(place.color(p.dim)).truncate());
                });
            });
        });
    }

    fn form(&mut self, ui: &mut Ui) {
        let id = Id::new("duplicates form");
        let is_new = std::mem::take(&mut self.is_new);
        let is_running = self.search.is_some();
        let is_valid = self.query().is_some();
        let form = &mut self.form;
        let (mut start, mut stop, mut submitted) = (false, false, false);
        let fields = |ui: &mut Ui, scale: f32| {
            let mut column = |ui: &mut Ui, width: f32, draw: &mut dyn FnMut(&mut Ui) -> bool| {
                ui.vertical(|ui| {
                    ui.set_width(width * scale);
                    submitted |= draw(ui);
                });
            };
            column(ui, 210.0, &mut |ui| {
                let name = id.with("name");
                field(ui, name, t().search_name, &mut form.name, is_new, None)
            });
            column(ui, 180.0, &mut |ui| {
                let (skip, text) = (id.with("skip"), &mut form.skip);
                field_with_hint(ui, skip, t().skip_folders, text, ".git; node_modules")
            });
            column(ui, 110.0, &mut |ui| {
                let size = id.with("size");
                field(ui, size, t().min_size, &mut form.min_size, false, None)
            });
        };
        let boxes = |ui: &mut Ui, _| {
            ui.horizontal(|ui| {
                ui.checkbox(&mut form.by_content, t().by_content)
                    .on_hover_text(t().duplicates_by_content_hint);
                ui.checkbox(&mut form.hidden, t().also_hidden);
            });
            ui.checkbox(&mut form.same_name, t().same_name);
        };
        let button = |ui: &mut Ui| {
            if is_running {
                stop = ui.button(t().stop_job).clicked();
                ui.spinner();
            } else {
                let label = t().start_search;
                let button = ui.add_enabled_ui(is_valid, |ui| primary_button(ui, label, false));
                start = button.inner.clicked();
            }
        };
        form_row(ui, id.with("row"), 516.0, fields, boxes, button);
        start |= submitted && !is_running;
        if !is_valid {
            complaint(ui, t().wrong_size);
        }
        if start {
            self.start(ui.ctx());
            self.list.take_keyboard(ui);
        }
        if stop {
            self.stop();
        }
    }

    fn state(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        if self.status.folders == 0 && self.search.is_none() {
            ui.horizontal_centered(|ui| note(ui, t().duplicates_note));
            return;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if !self.groups.is_empty() {
                let text = format!("{}  {}", icon::ARROW_SQUARE_IN, t().results_to_pane);
                let button = ui.button(text);
                button.widget_info(|| {
                    WidgetInfo::labeled(WidgetType::Button, true, t().results_to_pane)
                });
                let keys = KeyboardShortcut::new(Modifiers::COMMAND, Key::Enter);
                let hint = ui.ctx().format_shortcut(&keys);
                if button.on_hover_text(hint).clicked() {
                    self.send(acts);
                }
                ui.menu_button(t().mark_copies, |ui| {
                    for (keep, label) in [
                        (Keep::Newest, t().all_but_newest),
                        (Keep::Oldest, t().all_but_oldest),
                        (Keep::First, t().all_but_first),
                    ] {
                        if ui.button(label).clicked() {
                            self.mark(keep);
                        }
                    }
                    if ui.button(t().mark_none).clicked() {
                        self.marked.clear();
                    }
                });
                ui.add_space(8.0);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| self.counts(ui));
        });
    }

    fn counts(&self, ui: &mut Ui) {
        let status = &self.status;
        let copies = self.groups.iter().flat_map(|group| &group.copies);
        let marked = copies.filter(|copy| self.marked.contains(&copy.path));
        let marked = marked.fold((0, 0), |(count, size), copy| {
            (count + 1, size + copy.entry.size)
        });
        let text = if marked.0 > 0 {
            fill(t().marked_copies, &[&marked.0, &format::size(marked.1)])
        } else {
            let waste = self.groups.iter();
            let waste = waste.map(|group| group.size * (group.copies.len() as u64 - 1));
            let waste = format::size(waste.sum());
            fill(t().duplicates_found, &[&self.groups.len(), &waste])
        };
        note(ui, text);
        if status.unreadable > 0 {
            let text = fill(t().unreadable, &[&status.unreadable]);
            let color = palette(ui).danger;
            ui.label(RichText::new(text).size(12.5).color(color));
        }
        if status.left_out > 0 {
            note(ui, fill(t().left_out, &[&status.left_out]));
        }
        if self.search.is_none() {
            if status.links > 0 {
                note(ui, fill(t().hard_links, &[&status.links])).on_hover_text(t().hard_links_hint);
            }
            return;
        }
        if status.bytes_total > 0 {
            let sizes = [status.bytes_done, status.bytes_total].map(format::size);
            note(ui, fill(t().of, &[&sizes[0], &sizes[1]]));
        }
        if let Some(path) = &status.current {
            let place = Location::new(self.place.fs.clone(), path.clone());
            let text = RichText::new(format::location(&place)).size(12.5);
            ui.add(Label::new(text.color(palette(ui).faint)).truncate());
        }
    }

    fn row(&mut self, list: &mut List, ui: &mut Ui, area: Rect, row: usize, acts: &mut Vec<Act>) {
        let p = palette(ui);
        let (left, right) = (area.left() + 10.0, area.right() - 10.0);
        let part = |from: f32, to: f32| Rect::from_x_y_ranges(from..=to, area.y_range());
        let response = ui.interact(area, Id::new(("duplicate", row)), Sense::click());
        list.draw_row(ui, area, row, &response);
        match self.rows[row] {
            Row::Group(index) => {
                let Group { size, copies } = &self.groups[index];
                let size = format::size(*size);
                let text = fill(t().copies_of_size, &[&copies.len(), &size]);
                response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, &text));
                let font = theme::medium(12.5);
                let end = line(
                    ui,
                    part(left, right),
                    &text,
                    font.clone(),
                    p.dim,
                    Align::Min,
                );
                if copies.iter().all(|copy| self.marked.contains(&copy.path)) {
                    let area = part(end.right() + 12.0, right);
                    line(ui, area, t().all_copies_marked, font, p.danger, Align::Min);
                }
            }
            Row::Copy(group, copy) => {
                let copy = &self.groups[group].copies[copy];
                let path = copy.path.relative_to(&self.place.path).unwrap_or_default();
                let path = ferro_vfs::names::display(path);
                let is_marked = self.marked.contains(&copy.path);
                response.widget_info(|| {
                    WidgetInfo::selected(WidgetType::Checkbox, true, is_marked, &*path)
                });
                let color = if is_marked { p.accent_text } else { p.text };
                let symbol = match is_marked {
                    true => icon::CHECK_SQUARE,
                    false => icon::SQUARE,
                };
                let area = part(left + 10.0, left + 28.0);
                let font = FontId::proportional(16.0);
                let faint = if is_marked { color } else { p.faint };
                line(ui, area, symbol, font, faint, Align::Center);
                let symbol = pos2(left + 38.0, area.top());
                let symbol = Rect::from_min_size(symbol, vec2(18.0, area.height()));
                let place = || Some(Location::new(self.place.fs.clone(), copy.path.clone()));
                file_icon(ui, symbol, &copy.entry, place);
                let area = part(left + 64.0, right - 140.0);
                let font = FontId::proportional(13.0);
                line(ui, area, &path, font.clone(), color, Align::Min);
                if let Some(time) = copy.entry.modified {
                    let area = part(right - 126.0, right);
                    line(ui, area, &format::time(time), font, p.dim, Align::Max);
                }
                let box_area = part(left, left + 34.0);
                let is_on_box = response
                    .interact_pointer_pos()
                    .is_some_and(|place| box_area.contains(place));
                if response.clicked() && is_on_box {
                    list.click(ui, row, true);
                    self.toggle(list);
                    return;
                }
            }
        }
        if response.clicked() {
            list.click(ui, row, false);
        }
        if response.double_clicked() {
            self.go_to(row, acts);
        }
    }
}

impl Page for DuplicatesPage {
    fn show(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        self.poll(&ui.ctx().clone());
        self.keys(ui, acts);
        let frame = |vertical: i8| Frame::new().inner_margin(Margin::symmetric(14, vertical));
        Panel::top("duplicates-header")
            .exact_size(44.0)
            .frame(frame(4))
            .show_inside(ui, |ui| self.header(ui, acts));
        Panel::top("duplicates-form")
            .frame(frame(12))
            .show_inside(ui, |ui| self.form(ui));
        if let (Some(search), Some(missing)) = (&self.search, self.status.missing) {
            let panel = Panel::top("duplicates-online").frame(frame(8));
            let answer = panel
                .show_inside(ui, |ui| online::banner(ui, missing))
                .inner;
            if let Some(may_fetch) = answer {
                search.fetch(may_fetch);
            }
        }
        Panel::bottom("duplicates-status")
            .exact_size(42.0)
            .frame(frame(4))
            .show_inside(ui, |ui| self.state(ui, acts));
        CentralPanel::default()
            .frame(frame(8))
            .show_inside(ui, |ui| {
                let empty = self.status.over.then(|| t().no_duplicates);
                let mut list = std::mem::replace(&mut self.list, List::new("duplicates"));
                let label = t().duplicates_list;
                list.show(ui, label, empty, self.rows.len(), |list, ui, area, row| {
                    self.row(list, ui, area, row, acts);
                });
                self.list = list;
            });
    }

    fn doing(&self) -> Doing {
        Doing::Searching
    }

    fn is_idle(&self) -> bool {
        self.search.is_none()
    }
}
