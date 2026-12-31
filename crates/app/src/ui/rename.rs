//! Renames many files by a rule, showing the result beforehand.

use super::{
    Page,
    bars::{self, close_button},
    complaint,
    dialogs::field,
    dropdown, fields,
    files::file_icon,
    icon_button, line, note, primary_button,
};
use crate::{
    app::Act,
    archives,
    background::Task,
    format,
    i18n::{fill, t},
    settings::Renaming,
    source::follow,
    theme::{self, palette},
};
use egui::containers::menu::{MenuButton, MenuConfig};
use egui::{
    Align, Button, CentralPanel, Context, DragValue, FontId, Frame, Id, Key, Label, Layout, Margin,
    Modifiers, Panel, PopupCloseBehavior, Rect, RichText, ScrollArea, Sense, Spinner, Ui,
    WidgetInfo, WidgetType, pos2, vec2,
};
use egui_phosphor::regular as icon;
use ferro_core::{
    Location,
    rename::{self, Case, Failure, Outcome, Problem, Row, Rule},
    sort::natural,
};
use ferro_memory::Doing;
use ferro_vfs::{Entry, ErrorKind, VPath};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

/// New names of items, which are given by their numbers.
type Names = Vec<(usize, String)>;

/// What happened to one item, with the names it had and should have.
struct Change {
    old: String,
    new: String,
    failure: Option<Failure>,
}

/// What the last change has done. It is shown until the user changes the rule, so that nobody
/// renames twice by accident.
struct Report {
    changes: HashMap<usize, Change>,
    /// All items. Those that failed come first.
    order: Vec<usize>,
    is_undo: bool,
}

impl Report {
    fn failed(&self) -> usize {
        let failures = self
            .changes
            .values()
            .filter_map(|change| change.failure.as_ref());
        failures.count()
    }

    /// `count` is that of all items.
    fn sort(&mut self, count: usize) {
        self.order = (0..count).collect();
        let is_fine = |index: &usize| {
            let change = self.changes.get(index);
            change.is_none_or(|change| change.failure.is_none())
        };
        self.order.sort_by_key(is_fine);
    }
}

/// Names that are being changed in the background.
struct Work {
    names: Names,
    task: Task<Vec<Outcome>>,
    /// How many are done.
    done: Arc<AtomicUsize>,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Rename,
    Undo,
    /// Again those that failed the last time.
    Retry,
}

/// What a row of the list says about its item.
enum State {
    /// The new name is a proposal, perhaps an impossible one.
    Planned(Option<Problem>),
    Renamed,
    Failed(String),
}

pub struct RenamePage {
    folder: Location,
    /// What to rename, with the folders that the items are in.
    items: Vec<(VPath, Entry)>,
    /// Other items in the same folders.
    others: HashSet<VPath>,
    /// Finds the others.
    look: Option<Task<HashSet<VPath>>>,
    rule: Rule,
    /// Whether the rule was used before, more or less.
    has_last: bool,
    saved: Vec<Renaming>,
    /// What the user calls a rule to save.
    title: String,
    /// What the rule does, or what is wrong with it.
    rows: Result<Vec<Row>, String>,
    work: Option<Work>,
    report: Option<Report>,
    /// The old names, to take the last change back.
    before: Names,
    is_new: bool,
}

impl RenamePage {
    /// `items` are given with the folders that they are in, which are `folder`
    /// or below it.
    pub fn new(
        folder: Location,
        items: Vec<(VPath, Entry)>,
        saved: Vec<Renaming>,
        last: Option<Rule>,
        context: &Context,
    ) -> Self {
        let mut page = Self {
            others: HashSet::new(),
            look: Some(look_around(&folder, &items, context)),
            folder,
            items,
            has_last: last.is_some(),
            rule: last.unwrap_or_default(),
            saved,
            title: String::new(),
            rows: Ok(Vec::new()),
            work: None,
            report: None,
            before: Vec::new(),
            is_new: true,
        };
        page.preview();
        page
    }

    fn preview(&mut self) {
        self.rows = rename::preview(&self.rule, &self.items, &self.others);
    }

    /// Names that would change, or nothing if one of the new names is impossible.
    fn changes(&self) -> Names {
        let Ok(rows) = &self.rows else {
            return Vec::new();
        };
        if rows.iter().any(|row| row.problem.is_some()) {
            return Vec::new();
        }
        let changed = rows.iter().enumerate();
        let changed = changed.filter(|(_, row)| row.old != row.new);
        changed
            .map(|(index, row)| (index, row.new.clone()))
            .collect()
    }

    fn start(&mut self, kind: Kind, names: Names, context: &Context) {
        if names.is_empty() || self.work.is_some() {
            return;
        }
        let fs = self.folder.fs.clone();
        let paths = names.iter().map(|(index, new)| {
            let (dir, entry) = &self.items[*index];
            (dir.child(&entry.name), new.clone())
        });
        let changes: Vec<_> = paths.collect();
        let done = Arc::<AtomicUsize>::default();
        let count = done.clone();
        let work = move || {
            let places = changes
                .iter()
                .map(|(path, _)| Location::new(fs.clone(), path.clone()));
            let places: Vec<_> = places.collect();
            archives::let_go(|file| places.iter().any(|place| file.is_in(place)));
            Ok(rename::apply_anywhere(&*fs, &changes, &count))
        };
        self.work = Some(Work {
            names,
            task: Task::start(context, work),
            done,
            kind,
        });
    }

    /// Takes those that failed once more.
    fn retry(&mut self, context: &Context) {
        let Some(report) = &self.report else { return };
        let failed = report.order.iter().filter_map(|index| {
            let change = &report.changes[index];
            change.failure.as_ref()?;
            Some((*index, change.new.clone()))
        });
        let names = failed.collect();
        self.start(Kind::Retry, names, context);
    }

    fn poll(&mut self, acts: &mut Vec<Act>) {
        if let Some(result) = self.look.as_ref().and_then(Task::poll) {
            self.look = None;
            self.others = result.unwrap_or_default();
            self.preview();
        }
        let result = self.work.as_ref().and_then(|work| work.task.poll());
        let Some(result) = result else { return };
        let Some(Work { names, kind, .. }) = self.work.take() else {
            return;
        };
        let outcomes = result.unwrap_or_default();
        let is_refused = |outcome: &rename::Outcome| {
            let failure = outcome.as_ref().err();
            failure.is_some_and(|failure| failure.error.kind == ErrorKind::Cancelled)
        };
        if !outcomes.is_empty() && outcomes.iter().all(is_refused) {
            // The user does not want to change the archive that all of them are in.
            self.is_new = true;
            return;
        }
        let last = self.report.take().filter(|_| kind == Kind::Retry);
        let mut report = last.unwrap_or_else(|| Report {
            changes: HashMap::new(),
            order: Vec::new(),
            is_undo: kind == Kind::Undo,
        });
        let mut before = Vec::new();
        let mut moves = Vec::new();
        for ((index, new), outcome) in names.into_iter().zip(outcomes) {
            let (dir, entry) = &mut self.items[index];
            let change = report.changes.entry(index).or_insert_with(|| Change {
                old: entry.name.clone(),
                new: new.clone(),
                failure: None,
            });
            change.failure = outcome.err();
            let name = match &change.failure {
                None => {
                    before.push((index, change.old.clone()));
                    Some(new)
                }
                Some(failure) => failure.left_as.clone(),
            };
            if let Some(name) = name {
                moves.push((dir.child(&entry.name), dir.child(&name)));
                entry.name = name;
            }
        }
        // Folders can have been renamed too. What was in them comes first.
        moves.sort_by(|(a, _), (b, _)| b.cmp(a));
        for (dir, _) in &mut self.items {
            *dir = follow(dir.clone(), &moves);
        }
        let others = std::mem::take(&mut self.others).into_iter();
        self.others = others.map(|path| follow(path, &moves)).collect();
        match kind {
            _ if report.is_undo => self.before.clear(),
            Kind::Retry => self.before.extend(before),
            // Otherwise the change before that can still be taken back.
            _ if before.is_empty() => {}
            _ => self.before = before,
        }
        report.sort(self.items.len());
        self.report = Some(report);
        self.is_new = true;
        self.preview();
        acts.push(Act::Renamed(self.folder.clone(), moves));
    }

    fn header(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        ui.horizontal_centered(|ui| {
            let color = palette(ui).accent_text;
            ui.label(RichText::new(icon::TEXT_AA).size(18.0).color(color));
            ui.label(RichText::new(t().cmd_multi_rename).font(theme::semibold(14.0)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let is_free = self.work.is_none();
                if ui.add_enabled_ui(is_free, close_button).inner {
                    acts.push(Act::ClosePage);
                }
                ui.add_space(8.0);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let place = RichText::new(format::location(&self.folder));
                    let color = palette(ui).dim;
                    ui.add(Label::new(place.color(color)).truncate());
                });
            });
        });
    }

    /// The saved rules, and a way to save this one.
    fn rules(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        const WIDTH: f32 = 288.0;
        /// For the field and the button below the rules.
        const REST: f32 = 110.0;
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing.y = 4.0;
        let mut removed = None;
        bars::long_menu_above(ui, REST, |ui| {
            for (index, saved) in self.saved.iter().enumerate() {
                ui.horizontal(|ui| {
                    let width = ui.available_width() - 28.0 - ui.spacing().item_spacing.x;
                    let left = Layout::top_down_justified(Align::Min);
                    let button = ui.allocate_ui_with_layout(vec2(width, 28.0), left, |ui| {
                        let button = Button::selectable(self.rule == saved.rule, &saved.name);
                        ui.add(button.truncate().min_size(vec2(0.0, 28.0)))
                    });
                    if button.inner.clicked() {
                        self.rule = saved.rule.clone();
                        self.has_last = false;
                        self.title.clone_from(&saved.name);
                        ui.close();
                    }
                    let label = fill(t().forget_rule, &[&saved.name]);
                    if icon_button(ui, icon::TRASH, &label, 28.0).clicked() {
                        removed = Some(index);
                    }
                });
            }
        });
        if let Some(index) = removed {
            self.saved.remove(index);
            acts.push(Act::SaveRules(self.saved.clone()));
        }
        if !self.saved.is_empty() {
            ui.separator();
        }
        let id = Id::new("rename many").with("title");
        let submitted = field(ui, id, t().rule_name, &mut self.title, false, None);
        let title = self.title.trim();
        let is_known = self.saved.iter().any(|saved| saved.name == title);
        let label = if is_known {
            t().replace_rule
        } else {
            t().save_rule
        };
        let can_save = !title.is_empty() && self.rows.is_ok();
        let button = Button::new(label).frame_when_inactive(true);
        let button = ui.add_enabled(can_save, button);
        if can_save && (submitted || button.clicked()) {
            self.saved.retain(|saved| saved.name != title);
            self.saved.push(Renaming {
                name: title.to_owned(),
                rule: self.rule.clone(),
            });
            self.saved.sort_by(|a, b| natural(&a.name, &b.name));
            acts.push(Act::SaveRules(self.saved.clone()));
            ui.close();
        }
    }

    fn form(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) -> bool {
        let id = Id::new("rename many");
        let is_new = std::mem::take(&mut self.is_new);
        let before = self.rule.clone();
        ui.spacing_mut().item_spacing.y = 10.0;
        let config = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
        MenuButton::new(format!("{}  {}", icon::BOOKMARK_SIMPLE, t().saved_rules))
            .config(config)
            .ui(ui, |ui| self.rules(ui, acts));
        if self.has_last {
            // A part of the form can be out of sight, and with it a text to replace.
            ui.horizontal(|ui| {
                note(ui, t().last_values);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(t().usual_values).clicked() {
                        self.rule = Rule::default();
                        self.has_last = false;
                        self.is_new = true;
                    }
                });
            });
        }
        let rule = &mut self.rule;
        let mut submitted = field(
            ui,
            id.with("name"),
            t().rename_name,
            &mut rule.name,
            is_new,
            None,
        );
        submitted |= field(
            ui,
            id.with("extension"),
            t().rename_extension,
            &mut rule.extension,
            false,
            None,
        );
        ui.menu_button(format!("{}  {}", icon::PLUS, t().placeholders), |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (token, meaning) in [
                ("[N]", t().token_name),
                ("[N1-3]", t().token_part),
                ("[E]", t().token_extension),
                ("[C]", t().token_counter),
                ("[P]", t().token_folder),
                ("[Y]-[M]-[D]", t().token_date),
                ("[h].[m].[s]", t().token_time),
            ] {
                let keys = RichText::new(token).monospace().size(12.0);
                let button = egui::Button::new(meaning).right_text(keys);
                if ui.add(button.min_size(vec2(260.0, 0.0))).clicked() {
                    rule.name.push_str(token);
                }
            }
        });
        ui.separator();
        submitted |= field(
            ui,
            id.with("find"),
            t().replace_this,
            &mut rule.find,
            false,
            None,
        );
        submitted |= field(
            ui,
            id.with("replace"),
            t().replace_by,
            &mut rule.replace,
            false,
            None,
        );
        ui.horizontal(|ui| {
            ui.checkbox(&mut rule.match_case, t().match_case);
            ui.checkbox(&mut rule.regex, t().regular_expression);
        });
        if let Err(error) = &self.rows {
            complaint(ui, error);
        }
        ui.separator();
        let cases = [
            (Case::Keep, t().case_keep),
            (Case::Lower, t().case_lower),
            (Case::Upper, t().case_upper),
            (Case::Title, t().case_title),
        ];
        dropdown(ui, id.with("case"), t().letters, &mut rule.case, cases);
        ui.columns(3, |columns| {
            let digits = &mut rule.counter_digits;
            number(&mut columns[0], t().counter_start, &mut rule.counter_start);
            number(&mut columns[1], t().counter_step, &mut rule.counter_step);
            let ui = &mut columns[2];
            note(ui, t().counter_digits);
            wide_number(ui, DragValue::new(digits).range(1..=12));
        });
        if self.rule != before {
            // This is about the names that the files have now.
            self.report = None;
            self.preview();
        }
        submitted
    }

    /// The lines that tell what the last change has done.
    fn result(&self, ui: &mut Ui, report: &Report) {
        let p = palette(ui);
        let failed = report.failed();
        let renamed = report.changes.len() - failed;
        let good = match report.is_undo {
            true => t().have_old_names,
            false => t().have_new_names,
        };
        let lines = [
            (renamed, good, icon::CHECK_CIRCLE, p.success),
            (failed, t().not_renamed, icon::WARNING_CIRCLE, p.danger),
        ];
        for (count, text, sign, color) in lines {
            if count > 0 {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(sign).size(16.0).color(color));
                    let text = fill(text, &[&count]);
                    ui.label(RichText::new(text).color(color));
                });
            }
        }
    }

    fn footer(&mut self, ui: &mut Ui, submitted: bool, acts: &mut Vec<Act>) {
        let context = ui.ctx().clone();
        let changes = self.changes();
        ui.horizontal_centered(|ui| {
            if let Some(work) = &self.work {
                note(ui, self.progress(work));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add(Spinner::new().size(20.0))
                });
                return;
            }
            let problems = self.rows.as_ref().map_or(0, |rows| {
                rows.iter().filter(|row| row.problem.is_some()).count()
            });
            if self.report.is_some() {
                // The result has more room above.
            } else if problems > 0 {
                complaint(ui, &fill(t().names_impossible, &[&problems]));
            } else {
                note(ui, fill(t().names_change, &[&changes.len()]));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(report) = &self.report {
                    let has_failed = report.failed() > 0;
                    if primary_button(ui, t().close, false).clicked() || submitted {
                        acts.push(Act::ClosePage);
                    }
                    if has_failed && ui.button(t().retry).clicked() {
                        self.retry(&context);
                    }
                } else {
                    let enabled = !changes.is_empty();
                    let button =
                        ui.add_enabled_ui(enabled, |ui| primary_button(ui, t().cmd_rename, false));
                    if enabled && (button.inner.clicked() || submitted) {
                        self.has_last = self.rule != Rule::default();
                        acts.push(Act::KeepRule(self.rule.clone()));
                        self.start(Kind::Rename, changes, &context);
                    }
                }
                if !self.before.is_empty() && ui.button(t().undo).clicked() {
                    self.start(Kind::Undo, self.before.clone(), &context);
                }
            });
        });
    }

    fn progress(&self, work: &Work) -> String {
        let (done, count) = (work.done.load(Ordering::Relaxed), work.names.len());
        if done == count && self.folder.file().is_some() {
            // Only now, the changes take effect.
            return t().writing_archive.to_owned();
        }
        fill(t().names_changed, &[&done, &count])
    }

    /// The item in a row of the list, with its old and new name.
    fn row(&self, row: usize) -> Option<(usize, &str, &str, State)> {
        let Some(report) = &self.report else {
            let row_there = self.rows.as_ref().ok()?.get(row)?;
            let state = State::Planned(row_there.problem);
            return Some((row, &row_there.old, &row_there.new, state));
        };
        let index = *report.order.get(row)?;
        let Some(change) = report.changes.get(&index) else {
            let name = &self.items[index].1.name;
            return Some((index, name, name, State::Planned(None)));
        };
        let state = match &change.failure {
            None => State::Renamed,
            Some(failure) => State::Failed(reason(failure)),
        };
        Some((index, &change.old, &change.new, state))
    }

    fn table(&self, ui: &mut Ui) {
        const HEIGHT: f32 = 26.0;
        let p = palette(ui);
        let count = match (&self.report, &self.rows) {
            (Some(report), _) => report.order.len(),
            (None, Ok(rows)) => rows.len(),
            (None, Err(_)) => 0,
        };
        let font = FontId::proportional(13.0);
        let halves = |area: Rect| {
            let middle = area.center().x;
            let area = area.shrink2(vec2(10.0, 0.0));
            (
                area.with_max_x(middle - 18.0),
                area.with_min_x(middle + 8.0),
            )
        };
        let (title, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        let (old, new) = halves(title);
        let small = theme::medium(12.0);
        line(ui, old, t().old_name, small.clone(), p.faint, Align::Min);
        line(ui, new, t().new_name, small, p.faint, Align::Min);
        let scroll = ScrollArea::vertical().auto_shrink(false);
        scroll.show_viewport(ui, |ui, viewport| {
            ui.set_height(HEIGHT * count as f32);
            let start = ui.max_rect().min;
            let width = ui.max_rect().width();
            let first = (viewport.top() / HEIGHT).max(0.0) as usize;
            let last = ((viewport.bottom() / HEIGHT).ceil() as usize).min(count);
            for number in first..last {
                let Some((index, old_name, new_name, state)) = self.row(number) else {
                    continue;
                };
                let (dir, entry) = &self.items[index];
                let min = pos2(start.x, start.y + HEIGHT * number as f32);
                let area = Rect::from_min_size(min, vec2(width, HEIGHT));
                let is_same = old_name == new_name;
                let [old_name, new_name] = [old_name, new_name].map(ferro_vfs::names::display);
                let (sign, sign_color, color) = match &state {
                    State::Planned(Some(_)) => (icon::ARROW_RIGHT, p.faint, p.danger),
                    State::Planned(None) if is_same => (icon::ARROW_RIGHT, p.faint, p.faint),
                    State::Planned(None) => (icon::ARROW_RIGHT, p.faint, p.text),
                    State::Renamed => (icon::CHECK_CIRCLE, p.success, p.text),
                    State::Failed(_) => (icon::WARNING_CIRCLE, p.danger, p.danger),
                };
                let (told, problem) = match state {
                    State::Planned(problem) => ("→", problem.map(explain)),
                    State::Renamed => ("✓", None),
                    State::Failed(reason) => ("✗", Some(reason)),
                };

                let response = ui.interact(area, Id::new(("renamed", number)), Sense::hover());
                response.widget_info(|| {
                    WidgetInfo::labeled(WidgetType::Label, true, format!("{told} {new_name}"))
                });
                if number % 2 == 1 {
                    let fill = p.raised.gamma_multiply(0.5);
                    ui.painter().rect_filled(area, theme::RADIUS as f32, fill);
                }
                let (old, new) = halves(area);
                let symbol = Rect::from_min_size(old.min, vec2(18.0, HEIGHT));
                let place = || {
                    let path = dir.child(&entry.name);
                    Some(Location::new(self.folder.fs.clone(), path))
                };
                file_icon(ui, symbol, entry, place);
                let old = old.with_min_x(old.left() + 26.0);
                let place = line(ui, old, &old_name, font.clone(), p.dim, Align::Min);
                if let Some(folder) = dir.relative_to(&self.folder.path) {
                    let rest = old.with_min_x(place.right() + 12.0);
                    let folder = ferro_vfs::names::display(folder);
                    let small = FontId::proportional(12.0);
                    line(ui, rest, &folder, small, p.faint, Align::Min);
                }
                let middle = area.center() - vec2(5.0, 0.0);
                let middle = Rect::from_center_size(middle, vec2(20.0, HEIGHT));
                let glyph = FontId::proportional(14.0);
                line(ui, middle, sign, glyph, sign_color, Align::Center);
                let place = line(ui, new, &new_name, font.clone(), color, Align::Min);
                if let Some(problem) = problem {
                    let rest = new.with_min_x(place.right() + 12.0);
                    let small = FontId::proportional(12.0);
                    let reason = problem.lines().next().unwrap_or_default();
                    line(ui, rest, reason, small, p.danger, Align::Min);
                    response.on_hover_text(problem);
                }
            }
        });
    }
}

/// Why an item does not have its new name, and which one it has if that is not the old one.
fn reason(failure: &Failure) -> String {
    let error = format::error(&failure.error);
    match &failure.left_as {
        Some(name) => {
            let name = ferro_vfs::names::display(name);
            format!("{} {error}", fill(t().is_called, &[&name]))
        }
        None => error,
    }
}

/// Finds what else is in the folders of the items.
fn look_around(
    folder: &Location,
    items: &[(VPath, Entry)],
    context: &Context,
) -> Task<HashSet<VPath>> {
    let fs = folder.fs.clone();
    let chosen = items.iter().map(|(dir, entry)| dir.child(&entry.name));
    let chosen: HashSet<_> = chosen.collect();
    let dirs: HashSet<_> = items.iter().map(|(dir, _)| dir.clone()).collect();
    Task::start(context, move || {
        let mut others = HashSet::new();
        for dir in dirs {
            // Without this, a name that exists is noticed only when renaming.
            let entries = fs.list(&dir).unwrap_or_default().into_iter();
            others.extend(entries.map(|entry| dir.child(&entry.name)));
        }
        others.retain(|path| !chosen.contains(path));
        Ok(others)
    })
}

fn number(ui: &mut Ui, label: &str, value: &mut i64) {
    note(ui, label);
    wide_number(ui, DragValue::new(value));
}

fn wide_number(ui: &mut Ui, value: DragValue) {
    let size = [ui.available_width(), 28.0];
    ui.add_sized(size, |ui: &mut Ui| fields::number(ui, value));
}

fn explain(problem: Problem) -> String {
    match problem {
        Problem::Invalid => t().err_name,
        Problem::Duplicate => t().name_twice,
        Problem::Exists => t().err_exists,
    }
    .to_owned()
}

impl Page for RenamePage {
    fn show(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        self.poll(acts);
        let is_popup_open = egui::Popup::is_any_open(ui.ctx());
        let escape = |input: &mut egui::InputState| {
            input.consume_key(Modifiers::NONE, Key::Escape)
                || input.consume_key(Modifiers::NONE, Key::F10)
        };
        if !is_popup_open && self.work.is_none() && ui.input_mut(escape) {
            acts.push(Act::ClosePage);
        }
        let frame = |vertical: i8| Frame::new().inner_margin(Margin::symmetric(14, vertical));
        Panel::top("rename-header")
            .exact_size(44.0)
            .frame(frame(4))
            .show_inside(ui, |ui| self.header(ui, acts));
        let mut submitted = false;
        let is_busy = self.work.is_some();
        Panel::left("rename-form")
            .exact_size(330.0)
            .resizable(false)
            .frame(frame(12))
            .show_inside(ui, |ui| {
                ScrollArea::vertical().show(ui, |ui| {
                    ui.add_enabled_ui(!is_busy, |ui| submitted = self.form(ui, acts));
                });
            });
        Panel::bottom("rename-footer")
            .exact_size(48.0)
            .frame(frame(4))
            .show_inside(ui, |ui| self.footer(ui, submitted, acts));
        if let Some(report) = &self.report {
            let lines = match report.failed() {
                0 => 1,
                failed if failed == report.changes.len() => 1,
                _ => 2,
            };
            Panel::bottom("rename-result")
                .exact_size(12.0 + 24.0 * lines as f32)
                .frame(frame(6))
                .show_inside(ui, |ui| {
                    ui.spacing_mut().interact_size.y = 24.0;
                    ui.spacing_mut().item_spacing.y = 0.0;
                    self.result(ui, report);
                });
        }
        CentralPanel::default()
            .frame(frame(8))
            .show_inside(ui, |ui| self.table(ui));
    }

    fn doing(&self) -> Doing {
        Doing::Files
    }

    fn is_idle(&self) -> bool {
        self.work.is_none() && self.look.is_none()
    }

    fn is_working(&self) -> bool {
        self.work.is_some()
    }

    fn want_to_leave(&mut self, acts: &mut Vec<Act>) {
        // Nobody would learn otherwise what has failed.
        if self.work.is_none() {
            acts.push(Act::ClosePage);
        }
    }
}
