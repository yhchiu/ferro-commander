//! Shows how two folders differ, and what will be done so that they do not.

use super::{
    Page,
    bars::{close_button, entry},
    complaint,
    dialogs::{Choice, field_with_hint, footer, window},
    dropdown, ending,
    files::file_icon,
    header::form_row,
    icon_button_at, line,
    list::List,
    note, online, primary_button, shortened, text_width,
};
use crate::{
    app::Act,
    format,
    i18n::{fill, t},
    theme::{self, palette},
    ui::{compare::File, viewer::Series},
};
use egui::{
    Align, CentralPanel, Color32, Context, CornerRadius, FontId, Frame, Id, Key, Label, Layout,
    Margin, Modifiers, Panel, Rect, RichText, Sense, Ui, WidgetInfo, WidgetType, vec2,
};
use egui_phosphor::regular as icon;
use ferro_core::{
    Location,
    jobs::{Action, CopyOptions},
    pattern::Pattern,
    sync::{
        Comparison, Failure, Item, Mode, Pair, Plan, Relation, Rules, Side, Status, Step, Totals,
    },
};
use ferro_memory::Doing;
use ferro_vfs::{Caps, ErrorKind, VfsError};
use std::{ops::RangeInclusive, sync::Arc, time::Duration};

const SIZE: f32 = 78.0;
const TIME: f32 = 122.0;
/// The column that tells what will be done.
const STEP: f32 = 92.0;
/// What names get at least. Otherwise the times are left out.
const NAME: f32 = 160.0;
/// For the symbol of a file.
const ICON: f32 = 26.0;
/// At the left and at the right of a row.
const MARGIN: f32 = 10.0;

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
    /// What the plan does. There can be too many items to count them for each frame.
    totals: Totals,
    failure: Option<Failure>,
    /// The items that are shown, by their index in the plan.
    rows: Vec<usize>,
    list: List,
    /// Whether there is a column for the files of each side, and not one for both.
    pub has_sides: bool,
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
            totals: Totals::default(),
            failure: None,
            rows: Vec::new(),
            list: List::new("differences"),
            has_sides: false,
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
                self.count();
                self.list();
            }
            Some(Err(failure)) => self.failure = Some(failure),
        }
        self.comparison = None;
    }

    fn count(&mut self) {
        self.totals = self.plan.as_ref().map(Plan::totals).unwrap_or_default();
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
        self.list.restart();
    }

    /// Decides about rows. `find` gets what is possible.
    fn decide(&mut self, rows: RangeInclusive<usize>, find: impl Fn(&[Step]) -> Option<Step>) {
        let Some(plan) = &mut self.plan else { return };
        for &index in self.rows.get(rows).unwrap_or_default() {
            if let Some(step) = find(&plan.choices(index)) {
                plan.set(index, step);
            }
        }
        self.count();
    }

    /// Goes on to the next thing that can be done with rows, beginning with what is
    /// planned for the one under the cursor.
    fn take_next(&mut self, cursor: usize, rows: RangeInclusive<usize>) {
        let Some(plan) = &self.plan else { return };
        let Some(&index) = self.rows.get(cursor) else {
            return;
        };
        let choices = plan.choices(index);
        let now = plan.items()[index].step;
        let place = choices.iter().position(|&step| step == now).unwrap_or(0);
        let next = choices[(place + 1) % choices.len()];
        self.decide(rows, |choices| choices.contains(&next).then_some(next));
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
        if !self.list.has_keyboard(ui) {
            return;
        }
        self.list.keys(ui, self.rows.len());
        let press = |modifiers, key| ui.input_mut(|input| input.consume_key(modifiers, key));
        if press(Modifiers::COMMAND, Key::A) {
            self.list.anchor = 0;
            self.list.cursor = self.rows.len().saturating_sub(1);
        }
        let chosen = self.list.chosen();
        for (key, side) in [(Key::ArrowRight, Side::Right), (Key::ArrowLeft, Side::Left)] {
            if press(Modifiers::NONE, key) {
                let copy = Step::Copy(side);
                self.decide(chosen.clone(), |choices| {
                    choices.contains(&copy).then_some(copy)
                });
            }
        }
        if press(Modifiers::NONE, Key::Delete) {
            self.decide(chosen.clone(), |choices| {
                let mut choices = choices.iter().copied();
                choices.find(|step| matches!(step, Step::Delete(_)))
            });
        }
        if press(Modifiers::NONE, Key::Backspace) {
            self.decide(chosen.clone(), |_| Some(Step::Nothing));
        }
        if press(Modifiers::NONE, Key::Space) {
            self.take_next(self.list.cursor, chosen);
        }
        if press(Modifiers::NONE, Key::F3) {
            acts.extend(self.view(self.list.cursor));
        }
    }

    /// Shows the file in a row, or how it differs from the one on the other side.
    fn view(&self, row: usize) -> Option<Act> {
        let plan = self.plan.as_ref()?;
        let item = &plan.items()[*self.rows.get(row)?];
        let file = |side| {
            let entry = item.entries[side].clone()?;
            let place = Location::new(plan.places[side].fs.clone(), item.paths[side].clone());
            (!entry.kind.is_dir_like()).then_some(File { place, entry })
        };
        Some(match (file(Side::Left), file(Side::Right)) {
            (Some(left), Some(right)) => Act::CompareFiles(Pair::new(left, right)),
            (left, right) => {
                let File { place, entry } = left.or(right)?;
                Act::View(Series::one(place, entry))
            }
        })
    }

    /// Opens the last question.
    fn ask(&mut self) {
        if self.plan.is_some() && !self.totals.is_nothing() {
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
                for (has_sides, symbol, title) in [
                    (true, icon::COLUMNS, t().sync_sides),
                    (false, icon::ROWS, t().sync_list),
                ] {
                    let is_on = self.has_sides == has_sides;
                    if icon_button_at(ui, symbol, title, 28.0, is_on).clicked() {
                        self.has_sides = has_sides;
                        acts.push(Act::ShowSides(has_sides));
                        // The keys go on where they were.
                        self.list.take_keyboard(ui);
                    }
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
        let mut submitted = false;
        let fields = |ui: &mut Ui, scale: f32| {
            ui.vertical(|ui| {
                ui.set_width(230.0 * scale);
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
                ui.set_width(230.0 * scale);
                let name = id.with("names");
                submitted = field_with_hint(
                    ui,
                    name,
                    t().sync_names,
                    &mut form.names,
                    "*.jpg; *.png | .git; node_modules",
                );
            });
        };
        let boxes = |ui: &mut Ui, is_beside: bool| {
            if is_beside {
                // As far down as the fields, which have labels.
                ui.add_space(20.0);
            }
            ui.horizontal(|ui| {
                ui.checkbox(&mut form.by_content, t().by_content)
                    .on_hover_text(t().by_content_hint);
                ui.checkbox(&mut form.hidden, t().also_hidden);
                ui.checkbox(&mut form.same, t().show_same);
            });
        };
        let button = |ui: &mut Ui| {
            if is_running {
                stop = ui.button(t().stop_job).clicked();
                ui.spinner();
            } else {
                start = ui.button(t().compare_again).clicked();
            }
        };
        form_row(ui, id.with("row"), 468.0, fields, boxes, button);
        start |= submitted;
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
            self.count();
        }
        if self.form.same != same {
            self.list();
        }
    }

    fn state(&mut self, ui: &mut Ui) {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let totals = self.totals;
            let is_ready = self.plan.is_some() && !totals.is_nothing();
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
        if std::mem::take(&mut self.is_new) {
            self.list.take_keyboard(ui);
        }
        let empty = self.plan.is_some().then(|| t().no_differences);
        let mut list = std::mem::replace(&mut self.list, List::new("differences"));
        list.show(
            ui,
            t().differences_list,
            empty,
            self.rows.len(),
            |list, ui, area, row| {
                self.row(list, ui, area, row, acts);
            },
        );
        self.list = list;
    }

    fn heads(&self, ui: &Ui, area: Rect) {
        let columns = Columns::new(area, self.has_sides);
        let color = palette(ui).faint;
        let font = || FontId::proportional(12.0);
        if self.has_sides {
            for side in Side::BOTH {
                let area = columns.icons[side].union(columns.times[side]);
                let place = format::location(&self.places[side]);
                let shown = ending(ui, &place, font(), area.width());
                line(ui, area, &shown, font(), palette(ui).dim, Align::Min);
                if shown != place {
                    let heading =
                        ui.interact(area, Id::new(("sync-heading", side)), Sense::hover());
                    heading.on_hover_text(place);
                }
            }
        } else {
            let area = columns.names.left;
            line(ui, area, t().col_name, font(), color, Align::Min);
            for (side, title) in [(Side::Left, t().left_side), (Side::Right, t().right_side)] {
                let area = columns.sizes[side].union(columns.times[side]);
                line(ui, area, title, font(), color, Align::Center);
            }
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

    fn row(&mut self, list: &mut List, ui: &mut Ui, area: Rect, row: usize, acts: &mut Vec<Act>) {
        let Some(plan) = &self.plan else { return };
        let p = palette(ui);
        let index = self.rows[row];
        let item = &plan.items()[index];
        let there = Side::BOTH.into_iter().find(|&s| item.entries[s].is_some());
        let there = there.unwrap_or(Side::Left);
        let path = |side: Side| {
            let path = item.paths[side].relative_to(&plan.places[side].path);
            ferro_vfs::names::display(path.unwrap_or_default()).into_owned()
        };
        let paths = Pair::new(path(Side::Left), path(Side::Right));
        let path = &paths[there];
        let (step, relation) = (item.step, explain(&item.relation));
        let response = ui.interact(area, Id::new(("difference", index)), Sense::click());
        let is_chosen = list.chosen().contains(&row);
        response.widget_info(|| {
            let label = format!("{path}: {relation}");
            WidgetInfo::selected(WidgetType::SelectableLabel, true, is_chosen, label)
        });
        list.draw_row(ui, area, row, &response);

        let columns = Columns::new(area, self.has_sides);
        for side in Side::BOTH {
            let Some(entry) = &item.entries[side] else {
                continue;
            };
            if self.has_sides || side == there {
                let place = || {
                    let path = item.paths[side].clone();
                    Some(Location::new(plan.places[side].fs.clone(), path))
                };
                file_icon(ui, columns.icons[side], entry, place);
                let goes = self.has_sides && step == Step::Delete(side);
                let color = if goes { p.danger } else { p.text };
                write_path(ui, columns.names[side], &paths[side], color);
            }
            let is_newer = item.relation == Relation::Newer(side);
            let color = if is_newer { p.text } else { p.dim };
            let font = || FontId::proportional(12.5);
            let place = columns.sizes[side];
            if !entry.kind.is_dir_like() && place.width() > 0.0 {
                let size = format::size(entry.size);
                line(ui, place, &size, font(), color, Align::Max);
            }
            let place = columns.times[side];
            if let Some(time) = entry.modified
                && place.width() > 0.0
            {
                line(ui, place, &format::time(time), font(), color, Align::Max);
            }
        }
        let choices = plan.choices(index);
        let button = ui.interact(columns.step, response.id.with("step"), Sense::click());
        let label = format!("{path}: {}", describe_step(step));
        let has_choice = choices.len() > 1;
        button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, has_choice, &label));
        if has_choice && button.hovered() {
            let area = columns.step.shrink2(vec2(6.0, 2.0));
            let radius = CornerRadius::same(theme::RADIUS);
            ui.painter().rect_filled(area, radius, p.raised);
        }
        draw_step(ui, columns.step, step, &item.relation);
        let hint = match &item.relation {
            Relation::Unknown(error) => format::error(error),
            _ => format!("{relation}\n{}", describe_step(step)),
        };
        let button = button.on_hover_text(hint);

        if response.clicked() || response.secondary_clicked() || button.clicked() {
            list.click(ui, row, !response.clicked());
        }
        if button.clicked() {
            self.take_next(list.cursor, list.chosen());
        }
        if response.double_clicked() {
            acts.extend(self.view(row));
        }
        response.context_menu(|ui| self.menu(list, ui, acts));
    }

    /// Everything that can be done with one of the chosen rows.
    fn menu(&mut self, list: &List, ui: &mut Ui, acts: &mut Vec<Act>) {
        ui.spacing_mut().item_spacing.y = 2.0;
        let Some(plan) = &self.plan else { return };
        let mut choices: Vec<Step> = Vec::new();
        for &index in self.rows.get(list.chosen()).unwrap_or_default() {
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
            self.decide(list.chosen(), |choices| {
                choices.contains(&step).then_some(step)
            });
        }
        ui.separator();
        if entry(ui, icon::EYE, t().cmd_view, "F3").clicked() {
            acts.extend(self.view(list.cursor));
        }
    }

    /// Tells what is going to happen, and does it if the user agrees.
    fn confirm(&mut self, context: &Context, acts: &mut Vec<Act>) {
        let (Some(plan), Some(trash)) = (&self.plan, &mut self.confirming) else {
            return;
        };
        let totals = self.totals;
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
                let missing = totals.missing[side];
                if !missing.is_empty() {
                    let size = format::size(missing.bytes);
                    note(ui, fill(t().sync_downloads, &[&missing.files, &size]));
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
    /// Both are the same if there is one column for the names of both sides.
    icons: Pair<Rect>,
    names: Pair<Rect>,
    /// Times have no room in narrow windows, and at last sizes have none, too.
    sizes: Pair<Rect>,
    times: Pair<Rect>,
    step: Rect,
}

impl Columns {
    fn new(area: Rect, has_sides: bool) -> Self {
        let area = area.shrink2(vec2(MARGIN, 0.0));
        if has_sides {
            Self::with_sides(area)
        } else {
            Self::with_list(area)
        }
    }

    fn with_list(area: Rect) -> Self {
        // Names are more important than times.
        let names = area.width() - ICON - 8.0 - STEP - 2.0 * (SIZE + TIME);
        let time = if names < NAME { 0.0 } else { TIME };
        let (rest, right_time) = cut_off(area, time);
        let (rest, right_size) = cut_off(rest, SIZE);
        let (rest, step) = cut_off(rest, STEP);
        let (rest, left_time) = cut_off(rest, time);
        let (rest, left_size) = cut_off(rest, SIZE);
        let (icon, name) = icon_and_name(rest);
        Self {
            icons: Pair::new(icon, icon),
            names: Pair::new(name, name),
            sizes: Pair::new(left_size, right_size),
            times: Pair::new(left_time, right_time),
            step,
        }
    }

    fn with_sides(area: Rect) -> Self {
        let half = (area.width() - STEP) / 2.0;
        // Names get half of it.
        let room = half / 2.0 - ICON;
        let size = if room >= SIZE { SIZE } else { 0.0 };
        let time = if room >= SIZE + TIME { TIME } else { 0.0 };
        let columns = |area: Rect| {
            let (rest, time) = cut_off(area, time);
            let (rest, size) = cut_off(rest, size);
            let (icon, name) = icon_and_name(rest);
            [icon, name, size, time]
        };
        let left = columns(area.with_max_x(area.left() + half));
        let right = columns(area.with_min_x(area.right() - half));
        let pair = |index: usize| Pair::new(left[index], right[index]);
        Self {
            icons: pair(0),
            names: pair(1),
            sizes: pair(2),
            times: pair(3),
            step: area.shrink2(vec2(half, 0.0)),
        }
    }
}

/// What is left of an area, and its right end with this width.
fn cut_off(area: Rect, width: f32) -> (Rect, Rect) {
    area.split_left_right_at_x(area.right() - width)
}

fn icon_and_name(area: Rect) -> (Rect, Rect) {
    let icon = Rect::from_min_size(area.min, vec2(18.0, area.height()));
    let name = area.left() + ICON..=(area.right() - 8.0).max(area.left() + ICON);
    (icon, Rect::from_x_y_ranges(name, area.y_range()))
}

/// The name of a file is more important than the folders that it is in, and of these, the last
/// ones are.
fn write_path(ui: &Ui, area: Rect, path: &str, color: Color32) {
    let font = || FontId::proportional(13.0);
    let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
    // There is always a sign that the file is in a folder.
    let (folder, sign) = match folder {
        "" => (String::new(), 0.0),
        folder => (format!("{folder}/"), text_width(ui, "…/", font())),
    };
    let name = shortened(ui, name, font(), area.width() - sign);
    let room = area.width() - text_width(ui, &name, font());
    let folder = ending(ui, &folder, font(), room);
    let faint = palette(ui).faint;
    let folder = line(ui, area, &folder, font(), faint, Align::Min);
    let rest = area.with_min_x(folder.right());
    line(ui, rest, &name, font(), color, Align::Min);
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
        Relation::Unknown(error) if *error == VfsError::online_only() => t().online_only,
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
        (Step::Nothing, Relation::Unknown(error)) if *error == VfsError::online_only() => {
            (icon::CLOUD, p.dim)
        }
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
        if let (Some(comparison), Some(missing)) = (&self.comparison, self.status.missing) {
            let panel = Panel::top("sync-online").frame(frame(8));
            let answer = panel
                .show_inside(ui, |ui| online::banner(ui, missing))
                .inner;
            if let Some(may_fetch) = answer {
                comparison.fetch(may_fetch);
            }
        }
        Panel::bottom("sync-status")
            .exact_size(46.0)
            .frame(frame(4))
            .show_inside(ui, |ui| self.state(ui));
        CentralPanel::default()
            .frame(frame(6))
            .show_inside(ui, |ui| self.list_items(ui, acts));
        self.confirm(&context, acts);
    }

    fn doing(&self) -> Doing {
        Doing::Comparing
    }

    fn is_idle(&self) -> bool {
        self.comparison.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    fn columns(width: f32, has_sides: bool) -> Columns {
        let area = Rect::from_min_size(pos2(14.0, 100.0), vec2(width, 26.0));
        let columns = Columns::new(area, has_sides);
        // Nothing covers anything else.
        let mut end = area.left();
        let mut check = |column: Rect| {
            assert!(
                column.left() >= end && column.width() >= 0.0,
                "{width}: {column}"
            );
            end = column.right();
        };
        for side in Side::BOTH {
            if has_sides || side == Side::Left {
                check(columns.icons[side]);
                check(columns.names[side]);
            }
            check(columns.sizes[side]);
            check(columns.times[side]);
            if side == Side::Left {
                check(columns.step);
            }
        }
        assert!(end <= area.right());
        columns
    }

    #[test]
    fn names_get_half_of_each_side() {
        // The width of the window, without the margins of the page
        for (width, has_size, has_time) in [
            (1920.0, true, true),
            (1184.0, true, true),
            (1050.0, true, true),
            (1000.0, true, false),
            (640.0, true, false),
            (584.0, true, false),
            (480.0, false, false),
            (300.0, false, false),
        ] {
            let columns = columns(width - 28.0, true);
            for side in Side::BOTH {
                assert_eq!(columns.sizes[side].width() > 0.0, has_size, "{width}");
                assert_eq!(columns.times[side].width() > 0.0, has_time, "{width}");
                let half = (width - 28.0 - 2.0 * MARGIN - STEP) / 2.0;
                let name = columns.names[side].width();
                assert!(name + 8.01 >= half / 2.0, "{width}: {name}");
            }
            let widths = [columns.names.left, columns.names.right].map(|name| name.width());
            assert!((widths[0] - widths[1]).abs() < 0.01);
        }
    }

    #[test]
    fn a_list_has_one_column_for_names() {
        for (width, has_time) in [
            (1184.0, true),
            (900.0, true),
            (640.0, false),
            (584.0, false),
        ] {
            let columns = columns(width - 28.0, false);
            assert_eq!(columns.names.left, columns.names.right);
            assert_eq!(columns.times.left.width() > 0.0, has_time, "{width}");
            assert!(columns.names.left.width() >= NAME, "{width}");
        }
    }
}
