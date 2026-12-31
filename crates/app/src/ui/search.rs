//! Looks for files in a folder and everything below it.

use super::{
    Page,
    bars::close_button,
    dialogs::{field, field_with_hint},
    dropdown,
    files::file_icon,
    header::form_row,
    line, note, online, primary_button,
};
use crate::{
    app::Act,
    archives::Searcher,
    format,
    i18n::{fill, t},
    theme::{self, palette},
    ui::viewer::Series,
};
use egui::{
    Align, CentralPanel, Color32, Context, CornerRadius, EventFilter, FontId, Frame, Id, Key,
    KeyboardShortcut, Label, Layout, Margin, Modifiers, Panel, Rect, RichText, ScrollArea, Sense,
    Stroke, StrokeKind, Ui, WidgetInfo, WidgetType, pos2, vec2,
};
use egui_phosphor::regular as icon;
use ferro_core::{
    Location,
    pattern::{Names, Pattern},
    search::{Found, Needle, Query, Search, Status},
};
use ferro_memory::Doing;
use ferro_vfs::{VPath, Vfs};
use std::{
    collections::HashSet,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const DAY: i64 = 24 * 60 * 60 * 1000;

/// What the user filled in.
struct Form {
    name: String,
    name_is_regex: bool,
    text: String,
    text_is_regex: bool,
    /// Names of folders.
    skip: String,
    match_case: bool,
    hidden: bool,
    subfolders: bool,
    in_archives: bool,
    min_size: String,
    max_size: String,
    /// Changed within this many days.
    days: Option<i64>,
}

pub struct SearchPage {
    /// Where to look next time.
    place: Location,
    form: Form,
    searcher: Searcher,
    search: Option<Search>,
    /// Where the results come from.
    searched: Location,
    found: Vec<Found>,
    status: Status,
    cursor: usize,
    reveal: bool,
    /// Rows that fit on the screen.
    room: usize,
    /// The first field gets the keyboard when the page is drawn next.
    is_new: bool,
}

impl SearchPage {
    pub fn new(place: Location, hidden: bool, searcher: Searcher) -> Self {
        Self {
            searched: place.clone(),
            place,
            form: Form {
                name: String::new(),
                name_is_regex: false,
                text: String::new(),
                text_is_regex: false,
                skip: String::new(),
                match_case: false,
                hidden,
                subfolders: true,
                in_archives: false,
                min_size: String::new(),
                max_size: String::new(),
                days: None,
            },
            searcher,
            search: None,
            found: Vec::new(),
            status: Status::default(),
            cursor: 0,
            reveal: false,
            room: 1,
            is_new: true,
        }
    }

    /// Shows the page again. The results are still there.
    pub fn reopen(&mut self, place: Location, searcher: Searcher) {
        self.place = place;
        self.searcher = searcher;
        self.is_new = self.found.is_empty();
    }

    pub fn is_on(&self, fs: &Arc<dyn Vfs>) -> bool {
        Arc::ptr_eq(&self.place.fs, fs) || Arc::ptr_eq(&self.searched.fs, fs)
    }

    /// What to look for, or what is wrong with the form.
    fn query(&self) -> Result<Query, String> {
        let form = &self.form;
        let size = |text: &str| match text.trim() {
            "" => Ok(None),
            text => match format::parse_size(text) {
                Some(size) => Ok(Some(size)),
                None => Err(t().wrong_size.to_owned()),
            },
        };
        let explain = |reason: String| fill(t().wrong_regex, &[&reason]);
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.map_or(0, |now| now.as_millis() as i64);
        Ok(Query {
            name: if form.name_is_regex {
                Pattern::regex(&form.name).map_err(explain)?
            } else {
                Pattern::new(&form.name)
            },
            text: match &*form.text {
                "" => None,
                text if form.text_is_regex => {
                    Some(Needle::regex(text, form.match_case).map_err(explain)?)
                }
                text => Some(Needle::new(text, form.match_case)),
            },
            min_size: size(&form.min_size)?,
            max_size: size(&form.max_size)?,
            modified_after: form.days.map(|days| now - days * DAY),
            modified_before: None,
            skip_hidden: !form.hidden,
            skip: Names::new(&form.skip),
            max_depth: (!form.subfolders).then_some(0),
        })
    }

    fn start(&mut self, context: &Context) {
        let Ok(query) = self.query() else { return };
        self.searched = self.place.clone();
        self.found.clear();
        self.status = Status::default();
        self.cursor = 0;
        self.reveal = true;
        let repaint = context.clone();
        let notify = move || repaint.request_repaint();
        let open = self.form.in_archives.then(|| self.searcher.opener());
        self.search = Some(Search::start(self.place.clone(), query, open, notify));
        context.memory_mut(|memory| memory.request_focus(list_id()));
    }

    fn stop(&mut self) -> bool {
        let Some(search) = self.search.take() else {
            return false;
        };
        self.found.extend(search.take());
        self.status.over = true;
        true
    }

    fn poll(&mut self, context: &Context) {
        let Some(search) = &self.search else { return };
        // The status comes first: once the search is over, nothing is added.
        self.status = search.status();
        self.found.extend(search.take());
        if self.status.over {
            self.search = None;
        } else {
            context.request_repaint_after(Duration::from_millis(100));
        }
    }

    /// Does something with the place of an item, for which archives may be opened.
    fn with_place(&self, found: &Found, act: impl FnOnce(Location) -> Act + 'static) -> Act {
        let (base, found) = (self.searched.clone(), found.clone());
        Act::WithArchives(Box::new(move |archives| {
            act(archives.places(&base, &[found]).remove(0))
        }))
    }

    fn keys(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let context = ui.ctx().clone();
        if egui::Popup::is_any_open(&context) {
            return;
        }
        let press = |modifiers, key| ui.input_mut(|input| input.consume_key(modifiers, key));
        if press(Modifiers::NONE, Key::Escape) {
            if !self.stop() {
                acts.push(Act::ClosePage);
            }
            return;
        }
        if press(Modifiers::NONE, Key::F10) {
            acts.push(Act::ClosePage);
        }
        if let Some(found) = self.found.get(self.cursor) {
            if press(Modifiers::COMMAND, Key::Enter) {
                return self.send(acts);
            }
            if !found.entry.kind.is_dir_like() {
                if press(Modifiers::NONE, Key::F3) {
                    acts.push(self.view());
                }
                if press(Modifiers::NONE, Key::F4) {
                    let entry = found.entry.clone();
                    acts.push(self.with_place(found, |place| Act::OpenEditor(place, entry)));
                }
            }
        }
        let focused = context.memory(|memory| memory.focused());
        if focused.is_some() && focused != Some(list_id()) {
            // Arrows lead from the fields into the list.
            if !self.found.is_empty() && press(Modifiers::NONE, Key::ArrowDown) {
                context.memory_mut(|memory| memory.request_focus(list_id()));
            }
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
            if press(Modifiers::NONE, key) {
                let last = self.found.len().saturating_sub(1);
                self.cursor = self.cursor.saturating_add_signed(step).min(last);
                self.reveal = true;
            }
        }
        if press(Modifiers::NONE, Key::Enter) {
            self.go_to(self.cursor, acts);
        }
    }

    /// Shows the files that were found, beginning with the one under the cursor.
    fn view(&self) -> Act {
        let is_file = |found: &&Found| !found.entry.kind.is_dir_like();
        let before = self.found[..self.cursor].iter().filter(is_file).count();
        let files: Vec<_> = self.found.iter().filter(is_file).cloned().collect();
        let base = self.searched.clone();
        Act::WithArchives(Box::new(move |archives| {
            let places = archives.places(&base, &files);
            let entries = files.into_iter().map(|found| found.entry);
            Act::View(Series::new(
                places.into_iter().zip(entries).collect(),
                before,
            ))
        }))
    }

    fn go_to(&self, index: usize, acts: &mut Vec<Act>) {
        if let Some(found) = self.found.get(index) {
            let (folder, name) = (found.dir.clone(), found.entry.name.clone());
            acts.push(self.with_place(found, |place| {
                Act::ShowFile(Location::new(place.fs, folder), name)
            }));
        }
    }

    /// Shows the results in the pane, where everything can be done with them.
    fn send(&mut self, acts: &mut Vec<Act>) {
        self.stop();
        // A pane only shows files that are in the same file system.
        let places = self.found.iter().map(|found| match found.archives.first() {
            Some(archive) => archive.clone(),
            None => found.dir.child(&found.entry.name),
        });
        let mut seen = HashSet::new();
        let places = places.filter(|place| seen.insert(place.clone())).collect();
        let base = self.searched.clone();
        acts.push(Act::ShowPlaces(base, places, HashSet::new()));
    }

    fn header(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        ui.horizontal_centered(|ui| {
            let color = palette(ui).accent_text;
            let symbol = RichText::new(icon::MAGNIFYING_GLASS).size(18.0);
            ui.label(symbol.color(color));
            ui.label(RichText::new(t().cmd_search).font(theme::semibold(14.0)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if close_button(ui) {
                    acts.push(Act::ClosePage);
                }
                ui.add_space(8.0);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let place = RichText::new(format::location(&self.place));
                    let color = palette(ui).dim;
                    ui.add(Label::new(place.color(color)).truncate());
                });
            });
        });
    }

    fn form(&mut self, ui: &mut Ui) {
        let id = Id::new("search");
        let is_new = std::mem::take(&mut self.is_new);
        let is_running = self.search.is_some();
        let problem = self.query().err();
        let form = &mut self.form;
        let (mut start, mut stop) = (false, false);
        let mut submitted = false;
        ui.columns(3, |columns| {
            let name = id.with("name");
            submitted |= field(
                &mut columns[0],
                name,
                t().search_name,
                &mut form.name,
                is_new,
                None,
            );
            let text = id.with("text");
            submitted |= field(
                &mut columns[1],
                text,
                t().search_text,
                &mut form.text,
                false,
                None,
            );
            let skip = id.with("skip");
            submitted |= field_with_hint(
                &mut columns[2],
                skip,
                t().skip_folders,
                &mut form.skip,
                ".git; node_modules",
            );
        });
        let fields = |ui: &mut Ui, scale: f32| {
            let mut size = |ui: &mut Ui, label, text: &mut String| {
                ui.vertical(|ui| {
                    ui.set_width(110.0 * scale);
                    submitted |= field(ui, id.with(label), label, text, false, None);
                });
            };
            size(ui, t().min_size, &mut form.min_size);
            size(ui, t().max_size, &mut form.max_size);
            ui.vertical(|ui| {
                ui.set_width(170.0 * scale);
                let options = [
                    (None, t().any_time),
                    (Some(1), t().last_day),
                    (Some(7), t().last_week),
                    (Some(31), t().last_month),
                    (Some(366), t().last_year),
                ];
                dropdown(ui, id.with("days"), t().changed_in, &mut form.days, options);
            });
        };
        let boxes = |ui: &mut Ui, _| {
            ui.horizontal(|ui| {
                ui.checkbox(&mut form.subfolders, t().subfolders);
                ui.checkbox(&mut form.hidden, t().also_hidden);
                ui.checkbox(&mut form.in_archives, t().in_archives);
                ui.checkbox(&mut form.match_case, t().match_case);
            });
            ui.horizontal(|ui| {
                ui.checkbox(&mut form.name_is_regex, t().name_is_regex);
                ui.checkbox(&mut form.text_is_regex, t().text_is_regex);
            });
        };
        let is_valid = problem.is_none();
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
        form_row(ui, id.with("row"), 406.0, fields, boxes, button);
        start |= submitted && is_valid && !is_running;
        if let Some(problem) = problem {
            super::complaint(ui, &problem);
        }
        if start {
            self.start(&ui.ctx().clone());
        }
        if stop {
            self.stop();
        }
    }

    fn state(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        if self.status.folders == 0 && self.search.is_none() {
            ui.horizontal_centered(|ui| note(ui, t().search_note));
            return;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if !self.found.is_empty() {
                let text = format!("{}  {}", icon::ARROW_SQUARE_IN, t().results_to_pane);
                let button = ui.button(text);
                button.widget_info(|| {
                    WidgetInfo::labeled(WidgetType::Button, true, t().results_to_pane)
                });
                let keys = KeyboardShortcut::new(Modifiers::COMMAND, Key::Enter);
                let mut hint = ui.ctx().format_shortcut(&keys);
                if self.found.iter().any(|found| !found.archives.is_empty()) {
                    hint = format!("{hint}\n{}", t().archives_to_pane);
                }
                if button.on_hover_text(hint).clicked() {
                    self.send(acts);
                }
                ui.add_space(8.0);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| self.counts(ui));
        });
    }

    fn counts(&self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            let status = &self.status;
            let found = self.found.len();
            note(ui, fill(t().found, &[&found, &status.folders]));
            if status.unreadable > 0 {
                let color = palette(ui).danger;
                let text = fill(t().unreadable, &[&status.unreadable]);
                ui.label(RichText::new(text).size(12.5).color(color));
            }
            if status.left_out > 0 {
                note(ui, fill(t().left_out, &[&status.left_out]));
            }
            if status.archives_left_out > 0 {
                note(
                    ui,
                    fill(t().archives_left_out, &[&status.archives_left_out]),
                );
            }
            if let (Some(_), Some((archives, folder))) = (&self.search, &status.current) {
                let mut paths = archives.iter().chain([folder]);
                let first = paths.next().unwrap_or(folder);
                let first = Location::new(self.searched.fs.clone(), first.clone());
                let mut text = format::location(&first);
                for path in paths {
                    text += &ferro_vfs::names::display(path.as_str());
                }
                let text = RichText::new(text).size(12.5);
                let color = palette(ui).faint;
                ui.add(Label::new(text.color(color)).truncate());
            }
        });
    }

    fn results(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        const HEIGHT: f32 = 27.0;
        let area = ui.available_rect_before_wrap();
        let list = ui.interact(area, list_id(), Sense::click());
        let nothing = self.found.is_empty() && self.status.over;
        let label = if nothing {
            t().nothing_found
        } else {
            t().results
        };
        list.widget_info(|| WidgetInfo::labeled(WidgetType::Other, true, label));
        ui.memory_mut(|memory| {
            let filter = EventFilter {
                vertical_arrows: true,
                ..Default::default()
            };
            memory.set_focus_lock_filter(list_id(), filter);
        });
        if self.found.is_empty() {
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
            ui.set_height(HEIGHT * self.found.len() as f32);
            let start = ui.max_rect().min;
            let width = ui.max_rect().width();
            let row_area = |index: usize| {
                let min = pos2(start.x, start.y + HEIGHT * index as f32);
                Rect::from_min_size(min, vec2(width, HEIGHT))
            };
            let first = (viewport.top() / HEIGHT).max(0.0) as usize;
            let last = ((viewport.bottom() / HEIGHT).ceil() as usize).min(self.found.len());
            for index in first..last {
                self.row(ui, row_area(index), index, acts);
            }
            if std::mem::take(&mut self.reveal) {
                ui.scroll_to_rect(row_area(self.cursor), None);
            }
        });
    }

    fn row(&mut self, ui: &mut Ui, area: Rect, index: usize, acts: &mut Vec<Act>) {
        let p = palette(ui);
        let Found {
            archives,
            dir,
            entry,
        } = &self.found[index];
        let name = format::name(entry);
        let response = ui.interact(area, Id::new(("found", index)), Sense::click());
        let is_cursor = index == self.cursor;
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::SelectableLabel, true, is_cursor, &name)
        });
        let shape = area.shrink2(vec2(0.0, 0.5));
        let radius = CornerRadius::same(theme::RADIUS);
        if is_cursor || response.hovered() {
            let fill = p.hover.gamma_multiply(if is_cursor { 1.0 } else { 0.5 });
            ui.painter().rect_filled(shape, radius, fill);
        }
        if is_cursor {
            let has_keyboard = ui.memory(|memory| memory.has_focus(list_id()));
            let color = if has_keyboard { p.accent } else { p.border };
            let stroke = Stroke::new(1.0_f32, color);
            ui.painter()
                .rect_stroke(shape, radius, stroke, StrokeKind::Inside);
        }

        let write = |ui: &Ui, from: f32, to: f32, text: &str, color: Color32, align| {
            let area = Rect::from_x_y_ranges(from..=to, area.y_range());
            line(ui, area, text, FontId::proportional(13.0), color, align);
        };
        let (left, right) = (area.left() + 10.0, area.right() - 10.0);
        let middle = left + (right - left - 224.0) * 0.45;
        let symbol = Rect::from_min_size(pos2(left, area.top()), vec2(18.0, area.height()));
        let place = || {
            let path = dir.child(&entry.name);
            let is_outside = archives.is_empty();
            is_outside.then(|| Location::new(self.searched.fs.clone(), path))
        };
        file_icon(ui, symbol, entry, place);
        write(ui, left + 26.0, middle - 12.0, &name, p.text, Align::Min);
        let depth = self.searched.path.segments().count();
        let paths = archives.iter().chain([dir]);
        let folder: Vec<_> = paths.flat_map(VPath::segments).skip(depth).collect();
        let folder = ferro_vfs::names::display(&folder.join("/")).into_owned();
        write(ui, middle, right - 224.0, &folder, p.dim, Align::Min);
        if !entry.kind.is_dir_like() {
            let size = format::size(entry.size);
            write(ui, right - 214.0, right - 140.0, &size, p.dim, Align::Max);
        }
        if let Some(time) = entry.modified {
            let time = format::time(time);
            write(ui, right - 126.0, right, &time, p.dim, Align::Max);
        }

        if response.clicked() {
            self.cursor = index;
            ui.memory_mut(|memory| memory.request_focus(list_id()));
        }
        if response.double_clicked() {
            self.go_to(index, acts);
        }
    }
}

fn list_id() -> Id {
    Id::new("found files")
}

impl Page for SearchPage {
    fn show(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let context = ui.ctx().clone();
        self.poll(&context);
        self.keys(ui, acts);
        let frame = |vertical: i8| Frame::new().inner_margin(Margin::symmetric(14, vertical));
        Panel::top("search-header")
            .exact_size(44.0)
            .frame(frame(4))
            .show_inside(ui, |ui| self.header(ui, acts));
        Panel::top("search-form")
            .frame(frame(12))
            .show_inside(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 10.0;
                self.form(ui);
            });
        if let (Some(search), Some(missing)) = (&self.search, self.status.missing) {
            let panel = Panel::top("search-online").frame(frame(8));
            let answer = panel
                .show_inside(ui, |ui| online::banner(ui, missing))
                .inner;
            if let Some(may_fetch) = answer {
                search.fetch(may_fetch);
            }
        }
        Panel::bottom("search-status")
            .exact_size(38.0)
            .frame(frame(4))
            .show_inside(ui, |ui| self.state(ui, acts));
        CentralPanel::default()
            .frame(frame(8))
            .show_inside(ui, |ui| self.results(ui, acts));
    }

    fn doing(&self) -> Doing {
        Doing::Searching
    }

    fn is_idle(&self) -> bool {
        self.search.is_none()
    }

    fn keep(self: Box<Self>) -> Option<Box<SearchPage>> {
        Some(self)
    }
}
