//! Shows how two folders differ, and what will be done so that they do not.

use super::{
    Page,
    bars::{close_button, entry},
    complaint,
    dialogs::{Choice, field_with, footer, window},
    dropdown,
    files::file_icon,
    line, note, primary_button, text_width,
};
use crate::{
    app::Act,
    format,
    i18n::{fill, t},
    theme::{self, palette},
    ui::viewer::Series,
};
use egui::{
    Align, CentralPanel, Color32, Context, CornerRadius, EventFilter, FontId, Frame, Id, Key,
    Label, Layout, Margin, Modifiers, Panel, Rect, RichText, ScrollArea, Sense, Ui, WidgetInfo,
    WidgetType, pos2, vec2,
};
use egui_phosphor::regular as icon;
use ferro_core::{
    Location,
    jobs::{Action, CopyOptions},
    pattern::Pattern,
    sync::{Comparison, Failure, Item, Mode, Pair, Plan, Relation, Rules, Side, Status, Step},
};
use ferro_vfs::{Caps, ErrorKind};
use std::{ops::RangeInclusive, sync::Arc, time::Duration};

const HEIGHT: f32 = 27.0;
const SIZE: f32 = 78.0;
const TIME: f32 = 122.0;
/// The column that tells what will be done.
const STEP: f32 = 92.0;

/// What the user can set.
struct Form {
    mode: Mode,
    names: String,
    by_content: bool,
    hidden: bool,
    /// Whether to show files that are the same as well.
    same: bool,
}

pub struct SyncPage {
    places: Pair<Location>,
    form: Form,
    /// How files are to be copied.
    options: CopyOptions,
    comparison: Option<Comparison>,
    status: Status,
    plan: Option<Plan>,
    failure: Option<Failure>,
    /// The items that are shown, by their index in the plan.
    rows: Vec<usize>,
    /// The row that the keys work on, and the other end of what is chosen.
    cursor: usize,
    anchor: usize,
    reveal: bool,
    /// Rows that fit on the screen.
    room: usize,
    /// The last question before something happens, and whether files go to the trash.
    confirming: Option<bool>,
    is_new: bool,
}

impl SyncPage {
    pub fn new(
        places: Pair<Location>,
        hidden: bool,
        options: CopyOptions,
        context: &Context,
    ) -> Self {
        let mut page = Self {
            places,
            form: Form {
                mode: Mode::default(),
                names: String::new(),
                by_content: false,
                hidden,
                same: false,
            },
            options,
            comparison: None,
            status: Status::default(),
            plan: None,
            failure: None,
            rows: Vec::new(),
            cursor: 0,
            anchor: 0,
            reveal: false,
            room: 1,
            confirming: None,
            is_new: true,
        };
        page.start(context);
        page
    }

    fn start(&mut self, context: &Context) {
        let rules = Rules {
            by_content: self.form.by_content,
            names: Pattern::new(&self.form.names),
            hidden: self.form.hidden,
        };
        self.plan = None;
        self.failure = None;
        self.rows.clear();
        self.status = Status::default();
        let repaint = context.clone();
        let notify = move || repaint.request_repaint();
        self.comparison = Some(Comparison::start(self.places.clone(), rules, notify));
    }

    fn poll(&mut self, context: &Context) {
        let Some(comparison) = &self.comparison else {
            return;
        };
        self.status = comparison.status();
        match comparison.take() {
            None => {
                context.request_repaint_after(Duration::from_millis(100));
                return;
            }
            Some(Ok(mut plan)) => {
                plan.suggest(self.form.mode);
                self.plan = Some(plan);
                self.list();
            }
            Some(Err(failure)) => self.failure = Some(failure),
        }
        self.comparison = None;
    }

    /// Finds out which items to show.
    fn list(&mut self) {
        let items = self.plan.as_ref().map_or(&[][..], Plan::items);
        let is_shown = |item: &Item| self.form.same || item.relation != Relation::Same;
        let rows = items.iter().enumerate();
        self.rows = rows
            .filter(|(_, item)| is_shown(item))
            .map(|(index, _)| index)
            .collect();
        self.cursor = 0;
        self.anchor = 0;
        self.reveal = true;
    }

    fn chosen(&self) -> RangeInclusive<usize> {
        let (a, b) = (self.cursor, self.anchor);
        a.min(b)..=a.max(b)
    }

    /// Decides about the chosen rows. `find` gets what is possible and what there is.
    fn decide(&mut self, find: impl Fn(&[Step], Step) -> Option<Step>) {
        let Some(plan) = &mut self.plan else { return };
        let (first, last) = (self.cursor.min(self.anchor), self.cursor.max(self.anchor));
        let rows = self.rows.get(first..=last).unwrap_or_default();
        for &index in rows {
            let choices = plan.choices(index);
            if let Some(step) = find(&choices, plan.items()[index].step) {
                plan.set(index, step);
            }
        }
    }

    /// Goes on to the next thing that can be done with the rows.
    fn take_next(&mut self) {
        let Some(plan) = &self.plan else { return };
        let Some(&index) = self.rows.get(self.cursor) else {
            return;
        };
        let choices = plan.choices(index);
        let now = plan.items()[index].step;
        let place = choices.iter().position(|&step| step == now).unwrap_or(0);
        let next = choices[(place + 1) % choices.len()];
        self.decide(|choices, _| choices.contains(&next).then_some(next));
    }

    fn keys(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let context = ui.ctx().clone();
        if self.confirming.is_some() || egui::Popup::is_any_open(&context) {
            return;
        }
        let press = |modifiers, key| ui.input_mut(|input| input.consume_key(modifiers, key));
        if press(Modifiers::NONE, Key::Escape) {
            match self.comparison.take() {
                Some(_) => self.status.over = true,
                None => acts.push(Act::ClosePage),
            }
            return;
        }
        if press(Modifiers::NONE, Key::F10) {
            acts.push(Act::ClosePage);
        }
        if press(Modifiers::COMMAND, Key::Enter) {
            return self.ask();
        }
        let focused = context.memory(|memory| memory.focused());
        if focused.is_some() && focused != Some(list_id()) {
            return;
        }
        let steps = [
            (Key::ArrowUp, -1),
            (Key::ArrowDown, 1),
            (Key::PageUp, -(self.room as isize)),
            (Key::PageDown, self.room as isize),
            (Key::Home, isize::MIN),
            (Key::End, isize::MAX),
        ];
        for (key, step) in steps {
            for modifiers in [Modifiers::SHIFT, Modifiers::NONE] {
                if press(modifiers, key) {
                    let last = self.rows.len().saturating_sub(1);
                    self.cursor = self.cursor.saturating_add_signed(step).min(last);
                    if modifiers == Modifiers::NONE {
                        self.anchor = self.cursor;
                    }
                    self.reveal = true;
                }
            }
        }
        if press(Modifiers::COMMAND, Key::A) {
            self.anchor = 0;
            self.cursor = self.rows.len().saturating_sub(1);
        }
        for (key, side) in [(Key::ArrowRight, Side::Right), (Key::ArrowLeft, Side::Left)] {
            if press(Modifiers::NONE, key) {
                let copy = Step::Copy(side);
                self.decide(|choices, _| choices.contains(&copy).then_some(copy));
            }
        }
        if press(Modifiers::NONE, Key::Delete) {
            self.decide(|choices, _| {
                let mut choices = choices.iter().copied();
                choices.find(|step| matches!(step, Step::Delete(_)))
            });
        }
        if press(Modifiers::NONE, Key::Backspace) {
            self.decide(|_, _| Some(Step::Nothing));
        }
        if press(Modifiers::NONE, Key::Space) {
            self.take_next();
        }
        if press(Modifiers::NONE, Key::F3) {
            acts.extend(self.view());
        }
    }

    /// Shows the file under the cursor, and the other version of it if there is one.
    fn view(&self) -> Option<Act> {
        let plan = self.plan.as_ref()?;
        let item = &plan.items()[*self.rows.get(self.cursor)?];
        let files = Side::BOTH.into_iter().filter_map(|side| {
            let entry = item.entries[side].clone()?;
            let place = Location::new(plan.places[side].fs.clone(), item.paths[side].clone());
            (!entry.kind.is_dir_like()).then_some((place, entry))
        });
        let files: Vec<_> = files.collect();
        (!files.is_empty()).then(|| Act::View(Series::new(files, 0)))
    }

    /// Opens the last question.
    fn ask(&mut self) {
        let totals = self.plan.as_ref().map(Plan::totals);
        if totals.is_some_and(|totals| !totals.is_nothing()) {
            self.confirming = Some(true);
        }
    }

    fn header(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        ui.horizontal_centered(|ui| {
            let p = palette(ui);
            let symbol = RichText::new(icon::ARROWS_CLOCKWISE).size(18.0);
            ui.label(symbol.color(p.accent_text));
            ui.label(RichText::new(t().sync_title).font(theme::semibold(14.0)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if close_button(ui) {
                    acts.push(Act::ClosePage);
                }
                ui.add_space(8.0);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let places = Side::BOTH.map(|side| format::location(&self.places[side]));
                    let text = places.join(&format!("  {}  ", icon::ARROWS_LEFT_RIGHT));
                    ui.add(Label::new(RichText::new(text).color(p.dim)).truncate());
                });
            });
        });
    }

    fn form(&mut self, ui: &mut Ui) {
        let id = Id::new("sync");
        let is_running = self.comparison.is_some();
        let (mode, same) = (self.form.mode, self.form.same);
        let form = &mut self.form;
        let (mut start, mut stop) = (false, false);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width(230.0);
                let options = [
                    (Mode::Both, t().sync_both),
                    (Mode::Update(Side::Right), t().update_right),
                    (Mode::Update(Side::Left), t().update_left),
                    (Mode::Mirror(Side::Right), t().mirror_right),
                    (Mode::Mirror(Side::Left), t().mirror_left),
                ];
                dropdown(ui, id.with("mode"), t().sync_mode, &mut form.mode, options);
            });
            ui.vertical(|ui| {
                ui.set_width(230.0);
                let name = id.with("names");
                start |= field_with(
                    ui,
                    name,
                    t().sync_names,
                    &mut form.names,
                    false,
                    None,
                    |edit| edit.hint_text("*.jpg; *.png | .git; node_modules"),
                );
            });
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add_space(20.0);
                ui.horizontal(|ui| {
                    ui.checkbox(&mut form.by_content, t().by_content)
                        .on_hover_text(t().by_content_hint);
                    ui.checkbox(&mut form.hidden, t().also_hidden);
                    ui.checkbox(&mut form.same, t().show_same);
                });
            });
            ui.with_layout(Layout::right_to_left(Align::Max), |ui| {
                if is_running {
                    stop = ui.button(t().stop_job).clicked();
                    ui.spinner();
                } else {
                    start |= ui.button(t().compare_again).clicked();
                }
            });
        });
        if start && !is_running {
            self.start(&ui.ctx().clone());
        }
        if stop {
            self.comparison = None;
        }
        if self.form.mode != mode
            && let Some(plan) = &mut self.plan
        {
            plan.suggest(self.form.mode);
        }
        if self.form.same != same {
            self.list();
        }
    }

    fn state(&mut self, ui: &mut Ui) {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let totals = self.plan.as_ref().map(Plan::totals).unwrap_or_default();
            let is_ready = !totals.is_nothing();
            let go = ui.add_enabled_ui(is_ready, |ui| primary_button(ui, t().sync_go, false));
            if go.inner.clicked() {
                self.ask();
            }
            ui.add_space(8.0);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                if self.comparison.is_some() {
                    return self.progress(ui);
                }
                let Some(plan) = &self.plan else { return };
                let mut parts = Vec::new();
                for (side, arrow) in [(Side::Right, "→"), (Side::Left, "←")] {
                    let copies = totals.copies[side];
                    if copies.items > 0 {
                        let size = format::size(copies.bytes);
                        parts.push(format!("{arrow} {} ({size})", copies.items));
                    }
                }
                let deleted = totals.deleted.left + totals.deleted.right;
                if deleted > 0 {
                    parts.push(fill(t().sync_deleted, &[&deleted]));
                }
                if parts.is_empty() {
                    parts.push(t().nothing_to_do.to_owned());
                }
                if plan.left_out > 0 {
                    parts.push(fill(t().not_compared, &[&plan.left_out]));
                }
                note(ui, parts.join("  ·  "));
            });
        });
    }

    fn progress(&self, ui: &mut Ui) {
        let status = &self.status;
        let text = if status.bytes_total > 0 {
            let sizes = [status.bytes_done, status.bytes_total].map(format::size);
            fill(t().of, &[&sizes[0], &sizes[1]])
        } else {
            fill(t().sync_found, &[&status.items, &status.folders])
        };
        note(ui, text);
        if let Some(path) = &status.current {
            let place = Location::new(self.places.left.fs.clone(), path.clone());
            let text = RichText::new(format::location(&place)).size(12.5);
            ui.add(Label::new(text.color(palette(ui).faint)).truncate());
        }
    }

    fn list_items(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        if let Some(failure) = &self.failure {
            let text = match failure {
                Failure::Overlap => t().sync_overlap.to_owned(),
                Failure::Unreadable(error) if error.kind == ErrorKind::Cancelled => String::new(),
                Failure::Unreadable(error) => format::error(error),
            };
            if !text.is_empty() {
                complaint(ui, &text);
            }
            return;
        }
        let head = ui.allocate_space(vec2(ui.available_width(), 24.0)).1;
        self.heads(ui, head);
        let area = ui.available_rect_before_wrap();
        let list = ui.interact(area, list_id(), Sense::click());
        let nothing = self.rows.is_empty() && self.plan.is_some();
        let label = if nothing {
            t().no_differences
        } else {
            t().differences_list
        };
        list.widget_info(|| WidgetInfo::labeled(WidgetType::Other, true, label));
        ui.memory_mut(|memory| {
            let filter = EventFilter {
                vertical_arrows: true,
                horizontal_arrows: true,
                ..Default::default()
            };
            memory.set_focus_lock_filter(list_id(), filter);
            if std::mem::take(&mut self.is_new) {
                memory.request_focus(list_id());
            }
        });
        if self.rows.is_empty() {
            if nothing {
                let place = Rect::from_center_size(area.center(), vec2(area.width(), 20.0));
                let (font, color) = (FontId::proportional(13.5), palette(ui).faint);
                line(ui, place, label, font, color, Align::Center);
            }
            return;
        }
        self.room = ((area.height() / HEIGHT) as usize).max(2) - 1;
        let scroll = ScrollArea::vertical().auto_shrink(false);
        scroll.show_viewport(ui, |ui, viewport| {
            ui.set_height(HEIGHT * self.rows.len() as f32);
            let start = ui.max_rect().min;
            let width = ui.max_rect().width();
            let row_area = |row: usize| {
                let min = pos2(start.x, start.y + HEIGHT * row as f32);
                Rect::from_min_size(min, vec2(width, HEIGHT))
            };
            let first = (viewport.top() / HEIGHT).max(0.0) as usize;
            let last = ((viewport.bottom() / HEIGHT).ceil() as usize).min(self.rows.len());
            for row in first..last {
                self.row(ui, row_area(row), row, acts);
            }
            if std::mem::take(&mut self.reveal) {
                ui.scroll_to_rect(row_area(self.cursor), None);
            }
        });
    }

    fn heads(&self, ui: &Ui, area: Rect) {
        let columns = Columns::new(area);
        let color = palette(ui).faint;
        let font = || FontId::proportional(12.0);
        line(ui, columns.name, t().col_name, font(), color, Align::Min);
        for (side, title) in [(Side::Left, t().left_side), (Side::Right, t().right_side)] {
            let area = columns.sizes[side].union(columns.times[side]);
            line(ui, area, title, font(), color, Align::Center);
        }
        line(
            ui,
            columns.step,
            t().sync_step,
            font(),
            color,
            Align::Center,
        );
    }

    fn row(&mut self, ui: &mut Ui, area: Rect, row: usize, acts: &mut Vec<Act>) {
        let Some(plan) = &self.plan else { return };
        let p = palette(ui);
        let index = self.rows[row];
        let item = &plan.items()[index];
        let there = Side::BOTH.into_iter().find(|&s| item.entries[s].is_some());
        let there = there.unwrap_or(Side::Left);
        let path = item.paths[there].relative_to(&plan.places[there].path);
        let path = ferro_vfs::names::display(path.unwrap_or_default()).into_owned();
        let (step, relation) = (item.step, explain(&item.relation));
        let response = ui.interact(area, Id::new(("difference", index)), Sense::click());
        let is_chosen = self.chosen().contains(&row);
        response.widget_info(|| {
            let label = format!("{path}: {relation}");
            WidgetInfo::selected(WidgetType::SelectableLabel, true, is_chosen, label)
        });
        let shape = area.shrink2(vec2(0.0, 0.5));
        let radius = CornerRadius::same(theme::RADIUS);
        if is_chosen || response.hovered() {
            let fill = p.hover.gamma_multiply(if is_chosen { 1.0 } else { 0.5 });
            ui.painter().rect_filled(shape, radius, fill);
        }

        let columns = Columns::new(area);
        if let Some(entry) = &item.entries[there] {
            file_icon(ui, columns.icon, entry);
        }
        write_path(ui, columns.name, &path);
        for side in Side::BOTH {
            let Some(entry) = &item.entries[side] else {
                continue;
            };
            let is_newer = item.relation == Relation::Newer(side);
            let color = if is_newer { p.text } else { p.dim };
            let font = || FontId::proportional(12.5);
            if !entry.kind.is_dir_like() {
                let size = format::size(entry.size);
                line(ui, columns.sizes[side], &size, font(), color, Align::Max);
            }
            if let Some(time) = entry.modified {
                let time = format::time(time);
                line(ui, columns.times[side], &time, font(), color, Align::Max);
            }
        }
        let choices = plan.choices(index);
        let button = ui.interact(columns.step, response.id.with("step"), Sense::click());
        let label = format!("{path}: {}", describe_step(step));
        let has_choice = choices.len() > 1;
        button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, has_choice, &label));
        if has_choice && button.hovered() {
            let area = columns.step.shrink2(vec2(6.0, 2.0));
            ui.painter().rect_filled(area, radius, p.raised);
        }
        draw_step(ui, columns.step, step, &item.relation);
        let hint = match &item.relation {
            Relation::Unknown(error) => format::error(error),
            _ => format!("{relation}\n{}", describe_step(step)),
        };
        let button = button.on_hover_text(hint);

        if response.clicked() || response.secondary_clicked() || button.clicked() {
            let is_range = ui.input(|input| input.modifiers.shift);
            let stays = (response.secondary_clicked() || button.clicked()) && is_chosen;
            if !stays {
                self.cursor = row;
                if !is_range {
                    self.anchor = row;
                }
            }
            ui.memory_mut(|memory| memory.request_focus(list_id()));
        }
        if button.clicked() {
            self.take_next();
        }
        if response.double_clicked() {
            acts.extend(self.view());
        }
        response.context_menu(|ui| self.menu(ui, acts));
    }

    /// Everything that can be done with one of the chosen rows.
    fn menu(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        ui.spacing_mut().item_spacing.y = 2.0;
        let Some(plan) = &self.plan else { return };
        let mut choices: Vec<Step> = Vec::new();
        for &index in self.rows.get(self.chosen()).unwrap_or_default() {
            for step in plan.choices(index) {
                if !choices.contains(&step) {
                    choices.push(step);
                }
            }
            if choices.len() == 5 {
                break;
            }
        }
        let mut wanted = None;
        for step in choices {
            let keys = match step {
                Step::Nothing => Key::Backspace,
                Step::Copy(Side::Left) => Key::ArrowLeft,
                Step::Copy(Side::Right) => Key::ArrowRight,
                Step::Delete(_) => Key::Delete,
            };
            let keys = egui::KeyboardShortcut::new(Modifiers::NONE, keys);
            let keys = ui.ctx().format_shortcut(&keys);
            if entry(ui, step_icon(step), describe_step(step), &keys).clicked() {
                wanted = Some(step);
            }
        }
        if let Some(step) = wanted {
            self.decide(|choices, _| choices.contains(&step).then_some(step));
        }
        ui.separator();
        if entry(ui, icon::EYE, t().cmd_view, "F3").clicked() {
            acts.extend(self.view());
        }
    }

    /// Tells what is going to happen, and does it if the user agrees.
    fn confirm(&mut self, context: &Context, acts: &mut Vec<Act>) {
        let (Some(plan), Some(trash)) = (&self.plan, &mut self.confirming) else {
            return;
        };
        let totals = plan.totals();
        let deletes = Side::BOTH.map(|side| totals.deleted[side] > 0);
        let choice = window(context, Id::new("sync now"), 520.0, t().sync_ask, |ui| {
            for side in Side::BOTH {
                let copies = totals.copies[side];
                let (replaced, deleted) = (totals.replaced[side], totals.deleted[side]);
                if copies.items + deleted == 0 {
                    continue;
                }
                let place = format::location(&plan.places[side]);
                ui.add(Label::new(RichText::new(place).font(theme::medium(13.5))).truncate());
                if copies.items > 0 {
                    let size = format::size(copies.bytes);
                    note(ui, fill(t().sync_copies, &[&copies.items, &size]));
                }
                if replaced > 0 {
                    note(ui, fill(t().sync_replaces, &[&replaced]));
                }
                if deleted > 0 {
                    complaint(ui, &fill(t().sync_deletes, &[&deleted]));
                }
                ui.add_space(4.0);
            }
            if deletes.contains(&true) {
                let is_local = |side: Side| plan.places[side].fs.caps().has(Caps::LOCAL);
                let has = |is_wanted: bool| {
                    let mut sides = Side::BOTH.into_iter().zip(deletes);
                    sides.any(|(side, deletes)| deletes && is_local(side) == is_wanted)
                };
                if has(true) {
                    ui.checkbox(trash, t().sync_trash);
                }
                if has(false) || !*trash {
                    note(ui, t().delete_note);
                }
            }
            let is_danger = deletes.contains(&true);
            footer(ui, t().sync_now, is_danger, true, false, false)
        });
        match choice {
            Some(Choice::Go) => {
                let action = Action::Sync {
                    plan: Arc::new(plan.clone()),
                    trash: *trash,
                    options: self.options,
                };
                self.confirming = None;
                acts.push(Act::ClosePage);
                acts.push(Act::Start(action));
            }
            Some(Choice::Leave) => self.confirming = None,
            None => {}
        }
    }
}

/// Where things are in a row.
struct Columns {
    icon: Rect,
    name: Rect,
    sizes: Pair<Rect>,
    times: Pair<Rect>,
    step: Rect,
}

impl Columns {
    fn new(area: Rect) -> Self {
        let mut right = area.right() - 10.0;
        let mut take = |width: f32| {
            let column = Rect::from_x_y_ranges(right - width..=right, area.y_range());
            right -= width;
            column
        };
        let right_time = take(TIME);
        let right_size = take(SIZE);
        let step = take(STEP);
        let left_time = take(TIME);
        let left_size = take(SIZE);
        let left = area.left() + 10.0;
        let icon = Rect::from_min_size(pos2(left, area.top()), vec2(18.0, area.height()));
        Self {
            icon,
            name: Rect::from_x_y_ranges(left + 26.0..=right - 8.0, area.y_range()),
            sizes: Pair::new(left_size, right_size),
            times: Pair::new(left_time, right_time),
            step,
        }
    }
}

/// The name of a file is more important than the folders that it is in.
fn write_path(ui: &Ui, area: Rect, path: &str) {
    let p = palette(ui);
    let font = || FontId::proportional(13.0);
    let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
    if folder.is_empty() {
        line(ui, area, name, font(), p.text, Align::Min);
        return;
    }
    let width = text_width(ui, name, font());
    let room = area.with_max_x((area.right() - width).max(area.left()));
    let folder = line(ui, room, &format!("{folder}/"), font(), p.faint, Align::Min);
    let rest = area.with_min_x(folder.right());
    line(ui, rest, name, font(), p.text, Align::Min);
}

fn explain(relation: &Relation) -> &'static str {
    match relation {
        Relation::Same => t().rel_same,
        Relation::Only(Side::Left) => t().rel_only_left,
        Relation::Only(Side::Right) => t().rel_only_right,
        Relation::Newer(Side::Left) => t().rel_newer_left,
        Relation::Newer(Side::Right) => t().rel_newer_right,
        Relation::Different => t().rel_different,
        Relation::Clash => t().rel_clash,
        Relation::Unknown(_) => t().rel_unknown,
    }
}

fn describe_step(step: Step) -> &'static str {
    match step {
        Step::Nothing => t().step_nothing,
        Step::Copy(Side::Left) => t().step_copy_left,
        Step::Copy(Side::Right) => t().step_copy_right,
        Step::Delete(Side::Left) => t().step_delete_left,
        Step::Delete(Side::Right) => t().step_delete_right,
    }
}

fn step_icon(step: Step) -> &'static str {
    match step {
        Step::Nothing => icon::MINUS,
        Step::Copy(Side::Left) => icon::ARROW_LEFT,
        Step::Copy(Side::Right) => icon::ARROW_RIGHT,
        Step::Delete(_) => icon::TRASH,
    }
}

fn draw_step(ui: &Ui, area: Rect, step: Step, relation: &Relation) {
    let p = palette(ui);
    let (symbol, color) = match (step, relation) {
        (Step::Nothing, Relation::Same) => (icon::EQUALS, p.faint),
        (Step::Nothing, Relation::Different) => (icon::QUESTION, p.accent_text),
        (Step::Nothing, Relation::Clash | Relation::Unknown(_)) => (icon::WARNING, p.danger),
        (Step::Nothing, _) => (icon::MINUS, p.faint),
        (Step::Copy(_), _) => (step_icon(step), p.accent_text),
        (Step::Delete(_), _) => (step_icon(step), p.danger),
    };
    // What will be deleted is on that side.
    let align = match step {
        Step::Delete(Side::Left) => Align::Min,
        Step::Delete(Side::Right) => Align::Max,
        _ => Align::Center,
    };
    let area = area.shrink2(vec2(16.0, 0.0));
    let color: Color32 = color;
    line(ui, area, symbol, FontId::proportional(16.0), color, align);
}

fn list_id() -> Id {
    Id::new("differences")
}

impl Page for SyncPage {
    fn show(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let context = ui.ctx().clone();
        self.poll(&context);
        self.keys(ui, acts);
        let frame = |vertical: i8| Frame::new().inner_margin(Margin::symmetric(14, vertical));
        Panel::top("sync-header")
            .exact_size(44.0)
            .frame(frame(4))
            .show_inside(ui, |ui| self.header(ui, acts));
        Panel::top("sync-form")
            .frame(frame(12))
            .show_inside(ui, |ui| self.form(ui));
        Panel::bottom("sync-status")
            .exact_size(46.0)
            .frame(frame(4))
            .show_inside(ui, |ui| self.state(ui));
        CentralPanel::default()
            .frame(frame(6))
            .show_inside(ui, |ui| self.list_items(ui, acts));
        self.confirm(&context, acts);
    }

    fn is_idle(&self) -> bool {
        self.comparison.is_none()
    }
}
