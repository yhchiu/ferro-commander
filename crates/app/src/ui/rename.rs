//! Renames many files by a rule, showing the result beforehand.

use super::{
    Page, bars::close_button, complaint, dialogs::field, dropdown, files::file_icon, line, note,
    primary_button,
};
use crate::{
    app::Act,
    background::Task,
    format,
    i18n::{fill, t},
    theme::{self, palette},
};
use egui::{
    Align, CentralPanel, Context, DragValue, FontId, Frame, Id, Key, Label, Layout, Margin,
    Modifiers, Panel, Rect, RichText, ScrollArea, Sense, Ui, WidgetInfo, WidgetType, pos2, vec2,
};
use egui_phosphor::regular as icon;
use ferro_core::{
    Location,
    rename::{self, Case, Problem, Renamed, Row, Rule},
};
use ferro_vfs::{Entry, VfsError};
use std::collections::{HashMap, HashSet};

pub struct RenamePage {
    folder: Location,
    entries: Vec<Entry>,
    /// Names of the other items in the folder.
    others: HashSet<String>,
    rule: Rule,
    /// What the rule does, or what is wrong with it.
    rows: Result<Vec<Row>, String>,
    /// Why items kept their names.
    errors: HashMap<String, VfsError>,
    work: Option<Task<Vec<Renamed>>>,
    /// The last change, to take it back: the rule, and pairs of names.
    done: Option<(Rule, Vec<(String, String)>)>,
    is_undoing: bool,
    is_new: bool,
}

impl RenamePage {
    /// `all` are the items of the folder.
    pub fn new(folder: Location, entries: Vec<Entry>, all: &[Entry]) -> Self {
        let chosen: HashSet<_> = entries.iter().map(|entry| &entry.name).collect();
        let names = all.iter().map(|entry| &entry.name);
        let others = names.filter(|name| !chosen.contains(name)).cloned();
        let mut page = Self {
            others: others.collect(),
            folder,
            entries,
            rule: Rule::default(),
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
        self.rows = rename::preview(&self.rule, &self.folder.path, &self.entries, &self.others);
    }

    /// Names that would change, or nothing if one of the new names is impossible.
    fn changes(&self) -> Vec<(String, String)> {
        let Ok(rows) = &self.rows else {
            return Vec::new();
        };
        if rows.iter().any(|row| row.problem.is_some()) {
            return Vec::new();
        }
        let changed = rows.iter().filter(|row| row.old != row.new);
        changed
            .map(|row| (row.old.clone(), row.new.clone()))
            .collect()
    }

    fn start(&mut self, pairs: Vec<(String, String)>, context: &Context) {
        if pairs.is_empty() || self.work.is_some() {
            return;
        }
        self.errors.clear();
        let folder = self.folder.clone();
        self.work = Some(Task::start(context, move || {
            Ok(rename::apply(&*folder.fs, &folder.path, pairs))
        }));
    }

    fn undo(&mut self, context: &Context) {
        if let Some((_, pairs)) = &self.done {
            self.is_undoing = true;
            self.start(pairs.clone(), context);
        }
    }

    fn poll(&mut self, acts: &mut Vec<Act>) {
        let Some(result) = self.work.as_ref().and_then(Task::poll) else {
            return;
        };
        self.work = None;
        let mut new_names = HashMap::new();
        for renamed in result.unwrap_or_default() {
            match renamed.result {
                Ok(()) => {
                    new_names.insert(renamed.old, renamed.new);
                }
                Err(error) => {
                    self.errors.insert(renamed.old, error);
                }
            }
        }
        for entry in &mut self.entries {
            if let Some(new) = new_names.get(&entry.name) {
                entry.name.clone_from(new);
            }
        }
        if std::mem::take(&mut self.is_undoing) {
            if let Some((rule, _)) = self.done.take() {
                self.rule = rule;
            }
        } else if !new_names.is_empty() {
            // The same rule once more would change the new names again.
            let rule = std::mem::take(&mut self.rule);
            let back = new_names.into_iter().map(|(old, new)| (new, old));
            self.done = Some((rule, back.collect()));
        }
        self.is_new = true;
        self.preview();
        acts.push(Act::Changed(self.folder.child("any")));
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

    fn form(&mut self, ui: &mut Ui) -> bool {
        let id = Id::new("rename many");
        let is_new = std::mem::take(&mut self.is_new);
        let before = self.rule.clone();
        let rule = &mut self.rule;
        ui.spacing_mut().item_spacing.y = 10.0;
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
            ui.add_sized(
                [ui.available_width(), 28.0],
                DragValue::new(digits).range(1..=12),
            );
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
            let visible = rows.iter().zip(&self.entries).enumerate();
            for (index, (row, entry)) in visible.take(last).skip(first) {
                let min = pos2(start.x, start.y + HEIGHT * index as f32);
                let area = Rect::from_min_size(min, vec2(width, HEIGHT));
                let error = self.errors.get(&row.old).map(format::error);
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
                file_icon(ui, symbol, entry);
                let old = old.with_min_x(old.left() + 26.0);
                let old_name = ferro_vfs::names::display(&row.old);
                line(ui, old, &old_name, font.clone(), p.dim, Align::Min);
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

fn number(ui: &mut Ui, label: &str, value: &mut i64) {
    note(ui, label);
    ui.add_sized([ui.available_width(), 28.0], DragValue::new(value));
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
                    ui.add_enabled_ui(!is_busy, |ui| submitted = self.form(ui));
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
        self.work.is_none()
    }
}
