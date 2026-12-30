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
    Modifiers, Panel, PopupCloseBehavior, Rect, RichText, ScrollArea, Sense, Ui, WidgetInfo,
    WidgetType, pos2, vec2,
};
use egui_phosphor::regular as icon;
use ferro_core::{
    Location,
    rename::{self, Case, Problem, Row, Rule},
    sort::natural,
};
use ferro_vfs::{Entry, VPath, VfsError};
use std::collections::{HashMap, HashSet};

/// New names of items, which are given by their numbers.
type Names = Vec<(usize, String)>;

pub struct RenamePage {
    folder: Location,
    /// What to rename, with the folders that the items are in.
    items: Vec<(VPath, Entry)>,
    /// Other items in the same folders.
    others: HashSet<VPath>,
    /// Finds the others.
    look: Option<Task<HashSet<VPath>>>,
    rule: Rule,
    saved: Vec<Renaming>,
    /// What the user calls a rule to save.
    title: String,
    /// What the rule does, or what is wrong with it.
    rows: Result<Vec<Row>, String>,
    /// Why items kept their names.
    errors: HashMap<usize, VfsError>,
    work: Option<(Names, Task<Vec<ferro_vfs::Result<()>>>)>,
    /// The last change, to take it back: the rule and the old names.
    done: Option<(Rule, Names)>,
    is_undoing: bool,
    is_new: bool,
}

impl RenamePage {
    /// `items` are given with the folders that they are in, which are `folder`
    /// or below it.
    pub fn new(
        folder: Location,
        items: Vec<(VPath, Entry)>,
        saved: Vec<Renaming>,
        context: &Context,
    ) -> Self {
        let mut page = Self {
            others: HashSet::new(),
            look: Some(look_around(&folder, &items, context)),
            folder,
            items,
            rule: Rule::default(),
            saved,
            title: String::new(),
            rows: Ok(Vec::new()),
            errors: HashMap::new(),
            work: None,
            done: None,
            is_undoing: false,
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

    fn start(&mut self, names: Names, context: &Context) {
        if names.is_empty() || self.work.is_some() {
            return;
        }
        self.errors.clear();
        let fs = self.folder.fs.clone();
        let paths = names.iter().map(|(index, new)| {
            let (dir, entry) = &self.items[*index];
            (dir.child(&entry.name), new.clone())
        });
        let changes: Vec<_> = paths.collect();
        let work = move || Ok(rename::apply_anywhere(&*fs, &changes));
        self.work = Some((names, Task::start(context, work)));
    }

    fn undo(&mut self, context: &Context) {
        if let Some((_, names)) = &self.done {
            self.is_undoing = true;
            self.start(names.clone(), context);
        }
    }

    fn poll(&mut self, acts: &mut Vec<Act>) {
        if let Some(result) = self.look.as_ref().and_then(Task::poll) {
            self.look = None;
            self.others = result.unwrap_or_default();
            self.preview();
        }
        let result = self.work.as_ref().and_then(|(_, task)| task.poll());
        let Some(result) = result else { return };
        let names = self.work.take().map_or(Vec::new(), |(names, _)| names);
        let mut old_names = Vec::new();
        let mut moves = Vec::new();
        for ((index, new), result) in names.into_iter().zip(result.unwrap_or_default()) {
            let (dir, entry) = &mut self.items[index];
            match result {
                Ok(()) => {
                    moves.push((dir.child(&entry.name), dir.child(&new)));
                    old_names.push((index, std::mem::replace(&mut entry.name, new)));
                }
                Err(error) => {
                    self.errors.insert(index, error);
                }
            }
        }
        // Folders can have been renamed too. What was in them comes first.
        moves.sort_by(|(a, _), (b, _)| b.cmp(a));
        for (dir, _) in &mut self.items {
            *dir = follow(dir.clone(), &moves);
        }
        let others = std::mem::take(&mut self.others).into_iter();
        self.others = others.map(|path| follow(path, &moves)).collect();
        if std::mem::take(&mut self.is_undoing) {
            if let Some((rule, _)) = self.done.take() {
                self.rule = rule;
            }
        } else if !old_names.is_empty() {
            // The same rule once more would change the new names again.
            let rule = std::mem::take(&mut self.rule);
            self.done = Some((rule, old_names));
        }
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
                if close_button(ui) {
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
            self.preview();
        }
        submitted
    }

    fn footer(&mut self, ui: &mut Ui, submitted: bool) {
        let context = ui.ctx().clone();
        let changes = self.changes();
        ui.horizontal_centered(|ui| {
            let problems = self.rows.as_ref().map_or(0, |rows| {
                rows.iter().filter(|row| row.problem.is_some()).count()
            });
            if !self.errors.is_empty() {
                complaint(ui, &fill(t().not_renamed, &[&self.errors.len()]));
            } else if problems > 0 {
                complaint(ui, &fill(t().names_impossible, &[&problems]));
            } else {
                note(ui, fill(t().names_change, &[&changes.len()]));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.work.is_some() {
                    ui.spinner();
                    return;
                }
                let enabled = !changes.is_empty();
                let button =
                    ui.add_enabled_ui(enabled, |ui| primary_button(ui, t().cmd_rename, false));
                if enabled && (button.inner.clicked() || submitted) {
                    self.start(changes, &context);
                }
                if self.done.is_some() && ui.button(t().undo).clicked() {
                    self.undo(&context);
                }
            });
        });
    }

    fn table(&self, ui: &mut Ui) {
        const HEIGHT: f32 = 26.0;
        let p = palette(ui);
        let empty = Vec::new();
        let rows = self.rows.as_ref().unwrap_or(&empty);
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
            ui.set_height(HEIGHT * rows.len() as f32);
            let start = ui.max_rect().min;
            let width = ui.max_rect().width();
            let first = (viewport.top() / HEIGHT).max(0.0) as usize;
            let last = ((viewport.bottom() / HEIGHT).ceil() as usize).min(rows.len());
            let visible = rows.iter().zip(&self.items).enumerate();
            for (index, (row, (dir, entry))) in visible.take(last).skip(first) {
                let min = pos2(start.x, start.y + HEIGHT * index as f32);
                let area = Rect::from_min_size(min, vec2(width, HEIGHT));
                let error = self.errors.get(&index).map(format::error);
                let problem = error.or_else(|| row.problem.map(explain));
                let new_name = ferro_vfs::names::display(&row.new);

                let response = ui.interact(area, Id::new(("renamed", index)), Sense::hover());
                response.widget_info(|| {
                    WidgetInfo::labeled(WidgetType::Label, true, format!("→ {new_name}"))
                });
                if index % 2 == 1 {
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
                let old_name = ferro_vfs::names::display(&row.old);
                let place = line(ui, old, &old_name, font.clone(), p.dim, Align::Min);
                if let Some(folder) = dir.relative_to(&self.folder.path) {
                    let rest = old.with_min_x(place.right() + 12.0);
                    let folder = ferro_vfs::names::display(folder);
                    let small = FontId::proportional(12.0);
                    line(ui, rest, &folder, small, p.faint, Align::Min);
                }
                let color = match (&problem, row.old == row.new) {
                    (Some(_), _) => p.danger,
                    (None, true) => p.faint,
                    (None, false) => p.text,
                };
                let middle = Rect::from_center_size(area.center(), vec2(20.0, HEIGHT));
                let arrow = icon::ARROW_RIGHT;
                line(ui, middle, arrow, font.clone(), p.faint, Align::Center);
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
            .show_inside(ui, |ui| self.footer(ui, submitted));
        CentralPanel::default()
            .frame(frame(8))
            .show_inside(ui, |ui| self.table(ui));
    }

    fn is_idle(&self) -> bool {
        self.work.is_none() && self.look.is_none()
    }
}
