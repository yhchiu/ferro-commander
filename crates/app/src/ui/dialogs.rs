//! Windows that ask before something happens.

use super::{
    archive_options::ArchiveOptions,
    checksum::{ProofForm, SumForm},
    complaint,
    connect::{self, ConnectForm},
    extract::ExtractForm,
    note,
    pack::PackForm,
    pane::select,
    parts::{CombineForm, SplitForm},
    primary_button,
    question::{QuestionForm, Reply},
    report::Report,
    settings::{self, SettingsPage, Sources},
};
use crate::{
    app::Act,
    background::Task,
    format,
    i18n::{fill, t},
    network::Site,
    theme::{self, palette},
    ui::{keys::KeyList, open_with::OpenWith, viewer::Series},
};
use egui::{
    Align, Context, Frame, Grid, Id, Key, Layout, Margin, Modal, RichText, Stroke, TextEdit, Ui,
    WidgetInfo, WidgetType,
};
use ferro_core::{
    Location,
    jobs::{Action, CopyOptions, Transfer},
    pattern::Pattern,
    rename,
    search::Measure,
};
use ferro_vfs::{Caps, Entry, Kind, LocalFs, MetaChange, VPath, VfsError, WriteMode, WriteOptions};
use std::path::PathBuf;

pub enum Dialog {
    Transfer(TransferForm),
    Remove(RemoveForm),
    Name(NameForm),
    Pattern {
        text: String,
        set: bool,
    },
    /// Asks what a tab is called.
    TabName {
        side: usize,
        index: usize,
        text: String,
    },
    Properties(Properties),
    OpenWith(Box<OpenWith>),
    Extract(ExtractForm),
    Pack(PackForm),
    ArchiveOptions(ArchiveOptions),
    /// Asks how to cut files into parts.
    Split(SplitForm),
    Combine(CombineForm),
    /// Asks for checksums.
    Sum(SumForm),
    /// Asks for the checksum that a file should have.
    Proof(ProofForm),
    /// What there is to know about many files.
    Report(Report),
    /// A plugin wants to know something about an archive.
    Question(QuestionForm),
    Connect(Box<ConnectForm>),
    /// Asks before a saved server is removed.
    Forget(Site),
    Settings(SettingsPage),
    /// The file, and the name of the plugin.
    RemovePlugin(PathBuf, String),
    Keys(Box<KeyList>),
    About,
    /// Tells where the report about a crash is.
    Crash(PathBuf),
    /// Another program changed the copy of this file of a server.
    Upload(u64, Location),
    Quit,
}

/// A dialog on the screen.
pub struct Open {
    pub dialog: Dialog,
    pub id: u64,
    /// Not drawn yet, so its first field gets the keyboard.
    pub is_new: bool,
}

/// What the user decided.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Go,
    Leave,
}

impl Open {
    /// Whether nothing happens in the background.
    pub fn is_idle(&self) -> bool {
        match &self.dialog {
            Dialog::Name(form) => form.work.is_none(),
            Dialog::Properties(form) => form.work.is_none(),
            Dialog::Connect(form) => form.is_idle(),
            Dialog::OpenWith(form) => form.is_idle(),
            Dialog::Pack(form) => form.is_idle(),
            _ => true,
        }
    }

    /// Draws the dialog. Returns whether it stays.
    pub fn show(&mut self, context: &Context, sources: Sources, acts: &mut Vec<Act>) -> bool {
        let is_new = std::mem::take(&mut self.is_new);
        let id = Id::new(("dialog", self.id));
        match &mut self.dialog {
            Dialog::Transfer(form) => form.show(context, id, is_new, acts),
            Dialog::Remove(form) => form.show(context, id, is_new, acts),
            Dialog::Name(form) => form.show(context, id, is_new, acts),
            Dialog::Properties(form) => form.show(context, id, is_new, acts),
            Dialog::OpenWith(form) => form.show(context, id, is_new, acts),
            Dialog::Extract(form) => form.show(context, id, is_new, acts),
            Dialog::Pack(form) => form.show(context, id, is_new, acts),
            Dialog::ArchiveOptions(form) => form.show(context, id, is_new, acts),
            Dialog::Split(form) => form.show(context, id, is_new, acts),
            Dialog::Combine(form) => form.show(context, id, is_new, acts),
            Dialog::Sum(form) => form.show(context, id, is_new, acts),
            Dialog::Proof(form) => form.show(context, id, is_new, acts),
            Dialog::Report(report) => report.show(context, id, is_new),
            Dialog::Question(form) => match form.show(context, id) {
                None => true,
                Some(reply) => {
                    if matches!(reply, Reply::Answer) {
                        form.answer();
                    }
                    false
                }
            },
            Dialog::Pattern { text, set } => {
                let title = if *set {
                    t().mark_title
                } else {
                    t().unmark_title
                };
                let choice = window(context, id, 420.0, title, |ui| {
                    let submitted = field(ui, id.with("text"), t().pattern, text, is_new, None);
                    note(ui, t().pattern_note);
                    footer(ui, t().ok, false, !text.is_empty(), false, submitted)
                });
                if choice == Some(Choice::Go) {
                    acts.push(Act::MarkPattern(Pattern::new(text), *set));
                }
                choice.is_none()
            }
            Dialog::TabName { side, index, text } => {
                let choice = window(context, id, 420.0, t().name_tab_title, |ui| {
                    let submitted = field(ui, id.with("text"), t().name, text, is_new, None);
                    note(ui, t().name_tab_note);
                    footer(ui, t().ok, false, true, false, submitted)
                });
                if choice == Some(Choice::Go) {
                    acts.push(Act::NameTab(*side, *index, std::mem::take(text)));
                }
                choice.is_none()
            }
            Dialog::Connect(form) => form.show(context, id, is_new, sources.network, acts),
            Dialog::Forget(site) => connect::forget(context, id, site, acts),
            Dialog::Settings(page) => settings::show(context, id, page, is_new, sources, acts),
            Dialog::RemovePlugin(path, name) => {
                let title = fill(t().remove_plugin_title, &[name]);
                let choice = window(context, id, 420.0, &title, |ui| {
                    note(ui, path.display().to_string());
                    footer(ui, t().remove, true, true, is_new, false)
                });
                if choice == Some(Choice::Go) {
                    acts.push(Act::RemovePlugin(std::mem::take(path)));
                }
                choice.is_none()
            }
            Dialog::Keys(list) => list.show(context, id, is_new, &sources.settings.keys, acts),
            Dialog::About => {
                let choice = window(context, id, 400.0, "Ferro Commander", |ui| {
                    let version = fill(t().version, &[&env!("CARGO_PKG_VERSION")]);
                    ui.label(t().about_note);
                    note(ui, version);
                    note(ui, t().license_note);
                    close_footer(ui, is_new)
                });
                choice.is_none()
            }
            Dialog::Upload(loan, place) => {
                let name = ferro_vfs::names::display(place.path.name().unwrap_or_default());
                let (title, go, leave) = match place.file() {
                    Some(_) => (t().update_title, t().update, t().keep_packed),
                    None => (t().upload_title, t().upload, t().keep_original),
                };
                let title = fill(title, &[&name]);
                let choice = window(context, id, 500.0, &title, |ui| {
                    ui.label(t().upload_note);
                    note(ui, format::location(place));
                    let mut choice = None;
                    buttons(ui, |ui| {
                        let go = primary_button(ui, go, false);
                        if is_new {
                            go.request_focus();
                        }
                        if go.clicked() || is_confirmed(ui) {
                            choice = Some(Choice::Go);
                        }
                        if ui.button(leave).clicked() {
                            choice = Some(Choice::Leave);
                        }
                    });
                    choice
                });
                acts.extend(choice.map(|choice| Act::Upload(*loan, choice == Choice::Go)));
                choice.is_none()
            }
            Dialog::Crash(path) => {
                let choice = window(context, id, 500.0, t().crash_title, |ui| {
                    note(ui, t().crash_note);
                    ui.label(path.display().to_string());
                    let mut choice = None;
                    buttons(ui, |ui| {
                        if primary_button(ui, t().show_report, false).clicked() {
                            choice = Some(Choice::Go);
                        }
                        if ui.button(t().close).clicked() {
                            choice = Some(Choice::Leave);
                        }
                    });
                    choice
                });
                if choice == Some(Choice::Go) {
                    let report = crate::pane::local(LocalFs::from_native(path));
                    acts.push(match report.fs.stat(&report.path) {
                        Ok(entry) => Act::View(Series::one(report, entry)),
                        Err(error) => {
                            Act::Complain(t().crash_title.to_owned(), format::error(&error))
                        }
                    });
                }
                choice.is_none()
            }
            Dialog::Quit => {
                let choice = window(context, id, 420.0, t().quit_title, |ui| {
                    note(ui, t().quit_note);
                    footer(ui, t().cmd_quit, true, true, is_new, false)
                });
                if choice == Some(Choice::Go) {
                    acts.push(Act::QuitNow);
                }
                choice.is_none()
            }
        }
    }
}

/// Draws a window in the middle of the others. Escape leaves it.
pub fn window<T>(
    context: &Context,
    id: Id,
    width: f32,
    title: &str,
    content: impl FnOnce(&mut Ui) -> Option<T>,
) -> Option<T>
where
    T: Leave,
{
    let style = context.global_style();
    let frame = Frame::new()
        .fill(style.visuals.window_fill)
        .stroke(style.visuals.window_stroke)
        .shadow(style.visuals.window_shadow)
        .corner_radius(style.visuals.window_corner_radius)
        .inner_margin(Margin::same(20));
    let modal = Modal::new(id).frame(frame).show(context, |ui| {
        ui.set_width(width.min(ui.ctx().content_rect().width() - 64.0));
        ui.spacing_mut().item_spacing.y = 10.0;
        ui.label(RichText::new(title).font(theme::semibold(16.0)));
        content(ui)
    });
    let is_escape = modal.is_top_modal
        && !modal.any_popup_open
        && context.input_mut(|input| input.consume_key(Default::default(), Key::Escape));
    modal.inner.or_else(|| is_escape.then(T::leave).flatten())
}

/// What Escape means.
pub trait Leave: Sized {
    fn leave() -> Option<Self>;
}

impl Leave for Choice {
    fn leave() -> Option<Self> {
        Some(Self::Leave)
    }
}

/// The place for the buttons at the end of a dialog. The first is on the right.
pub fn buttons<T>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> T) -> T {
    ui.add_space(6.0);
    let size = egui::vec2(ui.available_width(), 28.0);
    let layout = Layout::right_to_left(Align::Center);
    ui.allocate_ui_with_layout(size, layout, content).inner
}

/// Whether Enter was pressed while nothing else has the keyboard, such as after
/// a click on a box.
pub fn is_confirmed(ui: &Ui) -> bool {
    ui.memory(|memory| memory.focused().is_none())
        && ui.input(|input| input.key_pressed(Key::Enter))
}

/// The buttons below a form. `submitted` is whether Enter was pressed in a field.
pub fn footer(
    ui: &mut Ui,
    label: &str,
    danger: bool,
    enabled: bool,
    take_keyboard: bool,
    submitted: bool,
) -> Option<Choice> {
    footer_with(ui, label, danger, enabled, take_keyboard, submitted, |_| {})
}

/// The same with something between the two buttons.
pub fn footer_with(
    ui: &mut Ui,
    label: &str,
    danger: bool,
    enabled: bool,
    take_keyboard: bool,
    submitted: bool,
    more: impl FnOnce(&mut Ui),
) -> Option<Choice> {
    let mut choice = None;
    buttons(ui, |ui| {
        let go = ui.add_enabled_ui(enabled, |ui| primary_button(ui, label, danger));
        if take_keyboard {
            go.inner.request_focus();
        }
        if go.inner.clicked() || (enabled && (submitted || is_confirmed(ui))) {
            choice = Some(Choice::Go);
        }
        more(ui);
        if ui.button(t().cancel).clicked() {
            choice = Some(Choice::Leave);
        }
    });
    choice
}

fn close_footer(ui: &mut Ui, take_keyboard: bool) -> Option<Choice> {
    let close = buttons(ui, |ui| ui.button(t().close));
    if take_keyboard {
        close.request_focus();
    }
    close.clicked().then_some(Choice::Leave)
}

/// A labelled line of text. Returns whether Enter was pressed in it.
pub fn field(
    ui: &mut Ui,
    id: Id,
    label: &str,
    text: &mut String,
    take_keyboard: bool,
    selected: Option<usize>,
) -> bool {
    field_with(ui, id, label, text, take_keyboard, selected, |edit| edit)
}

/// The same with a special way of typing.
pub fn field_with(
    ui: &mut Ui,
    id: Id,
    label: &str,
    text: &mut String,
    take_keyboard: bool,
    selected: Option<usize>,
    change: impl for<'a> FnOnce(TextEdit<'a>) -> TextEdit<'a>,
) -> bool {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        note(ui, label);
        let edit = TextEdit::singleline(text)
            .id(id)
            .margin(Margin::symmetric(10, 7))
            // The keyboard stays here if something is wrong with the text.
            .return_key(None)
            .desired_width(f32::INFINITY);
        let response = ui.add(change(edit));
        response.widget_info(|| WidgetInfo::labeled(WidgetType::TextEdit, true, label));
        if take_keyboard {
            response.request_focus();
            let end = selected.unwrap_or_else(|| text.chars().count());
            select(ui, id, 0, end);
        }
        response.has_focus() && ui.input(|input| input.key_pressed(Key::Enter))
    })
    .inner
}

/// “name” or a number of items.
pub fn describe(names: &[String]) -> String {
    match names {
        [name] => fill(t().this_item, &[name]),
        _ => fill(t().many_items, &[&names.len()]),
    }
}

fn names_of(paths: &[VPath]) -> Vec<String> {
    let name = |path: &VPath| ferro_vfs::names::display(path.name().unwrap_or("/")).into_owned();
    paths.iter().map(name).collect()
}

pub struct TransferForm {
    moves: bool,
    from: Location,
    items: Vec<VPath>,
    /// The folder that the text is relative to.
    to: Location,
    folder: String,
    name: String,
    options: CopyOptions,
}

impl TransferForm {
    pub fn new(
        moves: bool,
        from: Location,
        items: Vec<VPath>,
        to: Location,
        options: CopyOptions,
    ) -> Self {
        let name = match &items[..] {
            [item] => item.name().unwrap_or_default().to_owned(),
            _ => String::new(),
        };
        Self {
            moves,
            from,
            items,
            folder: format::location(&to),
            to,
            name,
            options,
        }
    }

    fn show(&mut self, context: &Context, id: Id, is_new: bool, acts: &mut Vec<Act>) -> bool {
        let what = describe(&names_of(&self.items));
        let (title, verb) = if self.moves {
            (t().move_title, t().cmd_move)
        } else {
            (t().copy_title, t().cmd_copy)
        };
        let title = fill(title, &[&what]);
        let is_single = self.items.len() == 1;
        let choice = window(context, id, 520.0, &title, |ui| {
            let mut submitted = field(
                ui,
                id.with("folder"),
                t().to_folder,
                &mut self.folder,
                is_new,
                None,
            );
            let mut valid = true;
            if is_single {
                submitted |= field(ui, id.with("name"), t().name, &mut self.name, false, None);
                valid = rename::is_valid(&self.name);
                if !valid {
                    complaint(ui, t().invalid_name);
                }
            }
            footer(ui, verb, false, valid, false, submitted)
        });
        if choice == Some(Choice::Go) {
            let to = crate::app::parse_location(&self.folder, &self.to);
            let old_name = self.items[0].name().unwrap_or_default();
            let transfer = Transfer {
                from: self.from.fs.clone(),
                items: self.items.clone(),
                to,
                new_name: (is_single && self.name != old_name).then(|| self.name.clone()),
                options: self.options,
            };
            acts.push(Act::Start(if self.moves {
                Action::Move(transfer)
            } else {
                Action::Copy(transfer)
            }));
        }
        choice.is_none()
    }
}

pub struct RemoveForm {
    from: Location,
    items: Vec<VPath>,
    permanent: bool,
}

impl RemoveForm {
    pub fn new(from: Location, items: Vec<VPath>, permanent: bool) -> Self {
        Self {
            from,
            items,
            permanent,
        }
    }

    fn show(&mut self, context: &Context, id: Id, is_new: bool, acts: &mut Vec<Act>) -> bool {
        let names = names_of(&self.items);
        let what = describe(&names);
        let has_trash = self.from.fs.caps().has(Caps::LOCAL);
        let permanent = self.permanent || !has_trash;
        let title = if permanent {
            t().delete_title
        } else {
            t().trash_title
        };
        let choice = window(context, id, 460.0, &fill(title, &[&what]), |ui| {
            const SHOWN: usize = 8;
            if names.len() > 1 {
                let p = palette(ui);
                let frame = Frame::new()
                    .fill(p.raised)
                    .corner_radius(theme::RADIUS)
                    .inner_margin(Margin::symmetric(12, 8));
                frame.show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 3.0;
                    for name in names.iter().take(SHOWN) {
                        ui.add(egui::Label::new(name).truncate());
                    }
                    if names.len() > SHOWN {
                        note(ui, fill(t().and_more, &[&(names.len() - SHOWN)]));
                    }
                });
            }
            if !has_trash {
                note(ui, t().no_trash_note);
            } else if permanent {
                note(ui, t().delete_note);
            }
            footer(ui, t().delete, true, true, is_new, false)
        });
        if choice == Some(Choice::Go) {
            let (fs, items) = (self.from.fs.clone(), self.items.clone());
            acts.push(Act::Start(if permanent {
                Action::Delete { fs, items }
            } else {
                Action::Trash { fs, items }
            }));
        }
        choice.is_none()
    }
}

pub enum NameKind {
    NewFolder,
    NewFile,
}

/// Asks for a name and creates something.
pub struct NameForm {
    kind: NameKind,
    dir: Location,
    text: String,
    work: Option<Task<()>>,
    error: Option<VfsError>,
}

impl NameForm {
    pub fn new(kind: NameKind, dir: Location) -> Self {
        Self {
            kind,
            dir,
            text: String::new(),
            work: None,
            error: None,
        }
    }

    fn show(&mut self, context: &Context, id: Id, is_new: bool, acts: &mut Vec<Act>) -> bool {
        if let Some(result) = self.work.as_ref().and_then(Task::poll) {
            self.work = None;
            match result {
                Ok(()) => {
                    acts.push(Act::Created(self.dir.clone(), self.text.clone()));
                    return false;
                }
                Err(error) => {
                    self.error = Some(error);
                    // The field lost it while it could not be used.
                    context.memory_mut(|memory| memory.request_focus(id.with("name")));
                }
            }
        }
        let title = match self.kind {
            NameKind::NewFolder => t().cmd_new_folder,
            NameKind::NewFile => t().cmd_new_file,
        };
        let choice = window(context, id, 420.0, title, |ui| {
            let before = self.text.clone();
            let is_busy = self.work.is_some();
            let submitted = ui.add_enabled_ui(!is_busy, |ui| {
                field(ui, id.with("name"), t().name, &mut self.text, is_new, None)
            });
            if self.text != before {
                self.error = None;
            }
            let is_valid = rename::is_valid(&self.text);
            if let Some(error) = &self.error {
                complaint(ui, &format::error(error));
            } else if !is_valid && !self.text.is_empty() {
                complaint(ui, t().invalid_name);
            }
            footer(
                ui,
                t().create,
                false,
                is_valid && !is_busy,
                false,
                submitted.inner,
            )
        });
        match choice {
            Some(Choice::Go) => {
                self.start(context);
                true
            }
            Some(Choice::Leave) => false,
            None => true,
        }
    }

    fn start(&mut self, context: &Context) {
        let (dir, name) = (self.dir.clone(), self.text.clone());
        let work: Box<dyn FnOnce() -> ferro_vfs::Result<()> + Send> = match &self.kind {
            NameKind::NewFolder => Box::new(move || dir.fs.create_dir(&dir.path.child(&name))),
            NameKind::NewFile => Box::new(move || {
                let options = WriteOptions::new(WriteMode::CreateNew);
                let path = dir.path.child(&name);
                dir.fs.open_write(&path, &options)?.finish()
            }),
        };
        self.error = None;
        self.work = Some(Task::start(context, work));
    }
}

pub struct Properties {
    dir: Location,
    /// The items and the folders they are in.
    items: Vec<(Location, Entry)>,
    folders: Vec<Measure>,
    mode: Option<u32>,
    work: Option<Task<()>>,
    error: Option<VfsError>,
}

impl Properties {
    /// `dir` is the folder that has all of the items in it or below it.
    pub fn new(mut dir: Location, items: Vec<(Location, Entry)>, context: &Context) -> Self {
        let folders = items
            .iter()
            .filter(|(_, entry)| entry.kind == Kind::Dir)
            .map(|(folder, entry)| {
                let context = context.clone();
                Measure::start(folder.child(&entry.name), move || context.request_repaint())
            })
            .collect();
        if let [(folder, _)] = &items[..] {
            dir = folder.clone();
        }
        let mode = match &items[..] {
            [(_, entry)] if dir.fs.caps().has(Caps::SET_MODE) && !entry.kind.is_link() => {
                entry.mode
            }
            _ => None,
        };
        Self {
            dir,
            items,
            folders,
            mode,
            work: None,
            error: None,
        }
    }

    fn show(&mut self, context: &Context, id: Id, is_new: bool, acts: &mut Vec<Act>) -> bool {
        if let Some(result) = self.work.as_ref().and_then(Task::poll) {
            self.work = None;
            match result {
                Ok(()) => {
                    let name = self.items[0].1.name.clone();
                    acts.push(Act::Created(self.dir.clone(), name));
                    return false;
                }
                Err(error) => self.error = Some(error),
            }
        }
        let names = self.items.iter().map(|(_, entry)| format::name(entry));
        let names: Vec<_> = names.collect();
        let title = match &names[..] {
            [name] => name.clone(),
            _ => fill(t().items, &[&names.len()]),
        };
        let choice = window(context, id, 440.0, &title, |ui| {
            let grid = Grid::new(id.with("facts")).num_columns(2);
            grid.spacing([24.0, 8.0]).show(ui, |ui| self.facts(ui));
            let has_change = match (&self.items[..], self.mode) {
                ([(_, entry)], Some(mode)) => entry.mode != Some(mode),
                _ => false,
            };
            if let Some(mode) = &mut self.mode {
                ui.add_space(4.0);
                permissions(ui, mode);
            }
            if let Some(error) = &self.error {
                complaint(ui, &format::error(error));
            }
            if has_change {
                footer(ui, t().apply, false, self.work.is_none(), false, false)
            } else {
                close_footer(ui, is_new)
            }
        });
        if choice == Some(Choice::Go) {
            let place = self.dir.child(&self.items[0].1.name);
            let change = MetaChange {
                mode: self.mode,
                modified: None,
            };
            let work = move || place.fs.set_meta(&place.path, &change);
            self.work = Some(Task::start(context, work));
            return true;
        }
        choice.is_none()
    }

    fn facts(&self, ui: &mut Ui) {
        let mut fact = |label: &str, value: String| {
            note(ui, label);
            ui.add(egui::Label::new(value).wrap().selectable(true));
            ui.end_row();
        };
        fact(t().location, format::location(&self.dir));
        if let [(_, entry)] = &self.items[..] {
            let target = entry.link_target.clone().unwrap_or_default();
            fact(
                t().kind,
                match entry.kind {
                    Kind::Dir => t().folder.to_owned(),
                    Kind::File => t().kind_file.to_owned(),
                    Kind::LinkToFile | Kind::LinkToDir => fill(t().kind_link, &[&target]),
                    Kind::Other => t().kind_special.to_owned(),
                },
            );
            if let Some(time) = entry.modified {
                fact(t().col_modified, format::time(time));
            }
        }
        let mut bytes: u64 = self.items.iter().map(|(_, entry)| entry.size).sum();
        let (mut files, mut folders, mut complete) = (0, 0, true);
        for measure in &self.folders {
            let size = measure.size();
            bytes += size.bytes;
            files += size.files;
            folders += size.folders;
            complete &= size.complete;
        }
        let text = fill(t().bytes, &[&format::size(bytes), &format::exact(bytes)]);
        fact(
            t().col_size,
            if complete {
                text
            } else {
                fill(t().at_least, &[&text])
            },
        );
        if !self.folders.is_empty() {
            let numbers = [&format::exact(files), &format::exact(folders)];
            fact(
                t().contains,
                fill(t().files_and_folders, &[numbers[0], numbers[1]]),
            );
        }
    }
}

fn permissions(ui: &mut Ui, mode: &mut u32) {
    let p = palette(ui);
    let frame = Frame::new()
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(theme::RADIUS)
        .inner_margin(12);
    frame.show(ui, |ui| {
        Grid::new("mode")
            .num_columns(4)
            .spacing([20.0, 6.0])
            .show(ui, |ui| {
                let text = format!("{} {:03o}", format::mode(*mode), *mode & 0o777);
                ui.label(RichText::new(text).monospace().color(p.dim));
                for title in [t().read, t().write, t().execute] {
                    note(ui, title);
                }
                ui.end_row();
                for (row, who) in [t().owner, t().group, t().others].into_iter().enumerate() {
                    ui.label(who);
                    for (column, what) in [t().read, t().write, t().execute].into_iter().enumerate()
                    {
                        let bit = 1 << (8 - (row * 3 + column));
                        let mut on = *mode & bit != 0;
                        let response = ui.checkbox(&mut on, "");
                        let label = format!("{who}: {what}");
                        response.widget_info(|| {
                            WidgetInfo::selected(WidgetType::Checkbox, true, on, &label)
                        });
                        if response.changed() {
                            *mode ^= bit;
                        }
                    }
                    ui.end_row();
                }
            });
    });
}
