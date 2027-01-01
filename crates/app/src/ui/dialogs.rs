//! Windows that ask before something happens.

use super::{
    archive_options::ArchiveOptions,
    checksum::{ProofForm, SumForm},
    complaint,
    connect::{self, ConnectForm},
    extract::ExtractForm,
    favorite::FavoriteForm,
    fields,
    links::LinkForm,
    listing::ListForm,
    note,
    pack::PackForm,
    pane::select,
    parts::{CombineForm, SplitForm},
    primary_button,
    properties::Properties,
    question::{QuestionForm, Reply},
    report::Report,
    settings::{self, SettingsPage, Sources},
    trash::PurgeForm,
    unlock::UnlockForm,
};
use crate::{
    app::Act,
    background::Task,
    ending::Ending,
    format,
    i18n::{fill, t},
    jobs::Program,
    network::Site,
    playing::Trouble,
    programs::Registered,
    settings::MainButton,
    theme::{self, palette},
    ui::{history::History, keys::KeyList, open_with::OpenWith, viewer::Series},
};
use egui::text_edit::TextEditOutput;
use egui::{
    Align, Context, Frame, Id, Key, Layout, Margin, Modal, Rect, RichText, ScrollArea, TextEdit,
    Ui, UiBuilder, WidgetInfo, WidgetType, vec2,
};
use ferro_core::{
    Location,
    jobs::{Action, CopyOptions, Transfer},
    pattern::Pattern,
    rename,
};
use ferro_memory::Doing;
use ferro_vfs::{Caps, ErrorKind, LocalFs, VPath, VfsError, WriteMode, WriteOptions};
use std::path::PathBuf;

/// Who has written the program.
const COPYRIGHT: &str = "Copyright (C) Yu-Hsiung Chiu";
/// The pages of the project.
const WEBSITE: &str = env!("CARGO_PKG_REPOSITORY");
const ISSUES: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/issues");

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
    History(History),
    Favorite(FavoriteForm),
    Extract(ExtractForm),
    Pack(PackForm),
    ArchiveOptions(ArchiveOptions),
    /// Asks how to cut files into parts.
    List(ListForm),
    Split(SplitForm),
    Link(LinkForm),
    Purge(PurgeForm),
    /// Asks for the password of a drive.
    Unlock(UnlockForm),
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
    /// Tells how the program ended the last time, if there is no report.
    Ending(Ending),
    /// Another program changed the copy of this file of a server.
    Upload(u64, Location),
    /// Which one to open if only the copy for other programs has some changes.
    Reopen(u64, Location, Program),
    /// The program runs, but does not play this file of a server.
    Unplayed(Location, Registered, Trouble),
    /// The site, and what is being played from there.
    Disconnect(u64, Vec<String>),
    /// Whether files are being processed, and what is being played.
    Quit(bool, Vec<String>),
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
            Dialog::Connect(form) => form.is_idle(),
            Dialog::OpenWith(form) => form.is_idle(),
            Dialog::Pack(form) => form.is_idle(),
            Dialog::Favorite(form) => form.is_idle(),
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
            Dialog::History(history) => history.show(context, id, is_new, acts),
            Dialog::Extract(form) => form.show(context, id, is_new, acts),
            Dialog::Pack(form) => form.show(context, id, is_new, acts),
            Dialog::ArchiveOptions(form) => form.show(context, id, is_new, acts),
            Dialog::List(form) => form.show(context, id, is_new, acts),
            Dialog::Split(form) => form.show(context, id, is_new, acts),
            Dialog::Link(form) => form.show(context, id, is_new, acts),
            Dialog::Purge(form) => form.show(context, id, is_new, acts),
            Dialog::Unlock(form) => form.show(context, id, is_new, acts),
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
            Dialog::Favorite(form) => form.show(context, id, is_new, sources, acts),
            Dialog::Forget(site) => {
                let title = fill(t().forget_title, &[&sources.network.title(site)]);
                connect::forget(context, id, site, &title, acts)
            }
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
                    note(ui, COPYRIGHT);
                    note(ui, t().license_note);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 20.0;
                        for (title, address) in [(t().website, WEBSITE), (t().report_issue, ISSUES)]
                        {
                            if ui.link(title).on_hover_text(address).clicked() {
                                acts.push(Act::Browse(address.to_owned()));
                            }
                        }
                    });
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
            Dialog::Reopen(loan, place, program) => {
                let name = ferro_vfs::names::display(place.path.name().unwrap_or_default());
                let title = fill(t().reopen_title, &[&name]);
                let choice = window(context, id, 500.0, &title, |ui| {
                    ui.label(t().reopen_note);
                    note(ui, format::location(place));
                    let mut choice = None;
                    buttons(ui, |ui| {
                        let copy = primary_button(ui, t().open_copy, false);
                        if is_new {
                            copy.request_focus();
                        }
                        if copy.clicked() || is_confirmed(ui) {
                            choice = Some(Which::Copy);
                        }
                        if ui.button(t().open_original).clicked() {
                            choice = Some(Which::Original);
                        }
                        if ui.button(t().cancel).clicked() {
                            choice = Some(Which::Neither);
                        }
                    });
                    choice
                });
                let loan = match choice {
                    Some(Which::Copy) => Some(Some(*loan)),
                    Some(Which::Original) => Some(None),
                    Some(Which::Neither) | None => None,
                };
                acts.extend(loan.map(|loan| Act::Reopen(loan, place.clone(), program.clone())));
                choice.is_none()
            }
            Dialog::Unplayed(place, program, trouble) => {
                let name = ferro_vfs::names::display(place.path.name().unwrap_or_default());
                let title = match trouble {
                    Trouble::Ignored => t().unplayed_title,
                    _ => t().stopped_playing_title,
                };
                // What is more likely to help comes first.
                let copies = matches!(trouble, Trouble::Ignored);
                let (mut copy, mut again) = (false, false);
                let choice = window(context, id, 480.0, &fill(title, &[&name]), |ui| {
                    let server = place.outermost().fs.label();
                    let program = &program.name;
                    note(
                        ui,
                        match trouble {
                            Trouble::Ignored => fill(t().unplayed_note, &[program]),
                            Trouble::Changed => fill(t().changed_playing_note, &[&server, program]),
                            Trouble::Failed(_) => {
                                fill(t().stopped_playing_note, &[&server, program])
                            }
                        },
                    );
                    if let Trouble::Failed(error) = trouble {
                        ui.label(format::error(error));
                    }
                    let (first, second) = match copies {
                        true => (t().cmd_open_copy, t().try_again),
                        false => (t().try_again, t().cmd_open_copy),
                    };
                    let mut is_second = false;
                    let choice = footer_with(ui, first, false, true, is_new, false, |ui| {
                        is_second = ui.button(second).clicked();
                    });
                    let is_first = choice == Some(Choice::Go);
                    copy = if copies { is_first } else { is_second };
                    again = if copies { is_second } else { is_first };
                    choice.or(is_second.then_some(Choice::Go))
                });
                let program = || Program::Registered(program.clone());
                if copy {
                    acts.push(Act::OpenCopy(place.clone(), program()));
                } else if again {
                    acts.push(Act::OpenWith(place.clone(), program()));
                }
                choice.is_none()
            }
            Dialog::Disconnect(site, played) => {
                let title = t().disconnect_playing_title;
                let choice = window(context, id, 440.0, title, |ui| {
                    list_played(ui, played);
                    footer(ui, t().disconnect, true, true, is_new, false)
                });
                if choice == Some(Choice::Go) {
                    acts.push(Act::DisconnectNow(*site));
                }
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
            Dialog::Ending(ending) => {
                let (title, text) = explain(*ending);
                let choice = window(context, id, 440.0, title, |ui| {
                    ui.label(text);
                    close_footer(ui, is_new)
                });
                choice.is_none()
            }
            Dialog::Quit(is_busy, played) => {
                let title = match is_busy {
                    true => t().quit_title,
                    false => t().quit_playing_title,
                };
                let choice = window(context, id, 440.0, title, |ui| {
                    if *is_busy {
                        note(ui, t().quit_note);
                    }
                    if !played.is_empty() {
                        list_played(ui, played);
                    }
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

/// Files that stop if somebody goes on.
fn list_played(ui: &mut Ui, played: &[String]) {
    note(ui, t().playing_note);
    for name in played {
        ui.add(egui::Label::new(name).truncate());
    }
}

/// A title and a text.
fn explain(ending: Ending) -> (&'static str, String) {
    let Ending::NoMemory { bytes, doing } = ending else {
        return (t().stopped_title, t().stopped_note.to_owned());
    };
    let what = match doing {
        Doing::Something => "",
        Doing::Viewing => t().memory_viewing,
        Doing::Pictures => t().memory_pictures,
        Doing::Editing => t().memory_editing,
        Doing::Comparing => t().memory_comparing,
        Doing::Searching => t().memory_searching,
        Doing::Archives => t().memory_archives,
        Doing::Packing => t().memory_packing,
        Doing::Files => t().memory_files,
    };
    let mut text = fill(t().memory_note, &[&format::size(bytes)]);
    for more in [what, t().memory_hint] {
        if !more.is_empty() {
            text = fill(t().two_sentences, &[&text, &more]);
        }
    }
    (t().memory_title, text)
}

/// Around the content of a window.
const MARGIN: i8 = 20;

/// Draws a window in the middle of the others. Escape leaves it. If there is not enough room
/// for it, everything below the title can be scrolled.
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
        .inner_margin(Margin::same(MARGIN));
    let modal = Modal::new(id).frame(frame).show(context, |ui| {
        ui.set_width(width.min(ui.ctx().content_rect().width() - 64.0));
        ui.spacing_mut().item_spacing.y = 10.0;
        let title = ui.label(RichText::new(title).font(theme::semibold(16.0)));
        let rest = 2.0 * f32::from(MARGIN) + title.rect.height() + 10.0 + 16.0;
        let height = ui.ctx().content_rect().height() - rest;
        ScrollArea::vertical()
            .max_height(height)
            .min_scrolled_height(height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let result = content(ui);
                follow_focus(ui, id);
                result
            })
            .inner
    });
    let is_escape = modal.is_top_modal
        && !modal.any_popup_open
        && context.input_mut(|input| input.consume_key(Default::default(), Key::Escape));
    modal.inner.or_else(|| is_escape.then(T::leave).flatten())
}

/// Brings into sight what gets the keyboard next, such as with the Tab key.
pub fn follow_focus(ui: &mut Ui, id: Id) {
    let id = id.with("focused");
    let is_here = |focused: Id| {
        let ctx = ui.ctx();
        // A response from there would react to the mouse as well.
        let widget = ctx.viewport(|state| state.this_pass.widgets.get(focused).copied());
        widget.filter(|widget| widget.layer_id == ui.layer_id())
    };
    let new = ui.memory(|memory| memory.focused()).and_then(is_here);
    let frame = ui.ctx().cumulative_frame_nr();
    let before: Option<(Option<Id>, u64)> = ui.data(|data| data.get_temp(id));
    // A window that was not there before shows its beginning.
    let old = before.filter(|(_, last)| last + 1 >= frame);
    let old = old.and_then(|(old, _)| old);
    let next = new.map(|new| new.id).or(old);
    ui.data_mut(|data| data.insert_temp(id, (next, frame)));
    if let Some(new) = new
        && old.is_some_and(|old| old != new.id)
    {
        ui.scroll_to_rect(new.rect, None);
    }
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

/// Which version of a file to open.
enum Which {
    Copy,
    Original,
    Neither,
}

impl Leave for Which {
    fn leave() -> Option<Self> {
        Some(Self::Neither)
    }
}

/// The place for the buttons at the end of a dialog without a main one. The first is on
/// the right.
pub fn plain_buttons<T>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> T) -> T {
    ui.add_space(6.0);
    let size = vec2(ui.available_width(), HEIGHT);
    let layout = Layout::right_to_left(Align::Center);
    ui.allocate_ui_with_layout(size, layout, content).inner
}

/// The place for the buttons at the end of a dialog. The first is the main one.
pub fn buttons<T>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> T) -> T {
    ui.add_space(6.0);
    let size = vec2(ui.available_width(), HEIGHT);
    let row = Rect::from_min_size(ui.cursor().min, size);
    answers(ui, row, content)
}

const HEIGHT: f32 = 28.0;

/// Sets where the main button of dialogs is from now on.
pub fn set_main_button(context: &Context, place: MainButton) {
    context.data_mut(|data| data.insert_temp(Id::new(MAIN_BUTTON), place));
}

const MAIN_BUTTON: &str = "main-button";

/// Puts buttons at the right end of `row`. The first is the main one, which is the first or
/// the last of them there, as the user likes it.
pub fn answers<T>(ui: &mut Ui, row: Rect, content: impl FnOnce(&mut Ui) -> T) -> T {
    let place = ui.data(|data| data.get_temp::<MainButton>(Id::new(MAIN_BUTTON)));
    if place.unwrap_or_default() == MainButton::Right {
        let layout = Layout::right_to_left(Align::Center);
        let place = UiBuilder::new().max_rect(row).layout(layout);
        return ui.scope_builder(place, content).inner;
    }
    // Where the first one begins depends on all of them. They are as wide as in the last
    // picture, and if not, this one is drawn again before anybody sees it.
    let id = ui.id().with("width-of-buttons");
    let known = ui.data(|data| data.get_temp::<f32>(id)).unwrap_or(0.0);
    let layout = Layout::left_to_right(Align::Center);
    let place = UiBuilder::new().max_rect(row.with_min_x(row.right() - known));
    let mut buttons = ui.new_child(place.layout(layout));
    let answer = content(&mut buttons);
    let used = buttons.min_rect();
    // If they were too wide, the dialog must not become wider for that.
    ui.advance_cursor_after_rect(Rect::from_x_y_ranges(row.x_range(), used.y_range()));
    if (used.width() - known).abs() > 0.1 {
        ui.data_mut(|data| data.insert_temp(id, used.width()));
        ui.ctx().request_discard("the buttons have another width");
        ui.ctx().request_repaint();
    }
    answer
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

pub fn close_footer(ui: &mut Ui, take_keyboard: bool) -> Option<Choice> {
    let close = plain_buttons(ui, |ui| ui.button(t().close));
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
    let show = fields::text;
    labelled(ui, id, label, text, "", take_keyboard, selected, show)
}

/// The same with a hint of what belongs there.
pub fn field_with_hint(ui: &mut Ui, id: Id, label: &str, text: &mut String, hint: &str) -> bool {
    labelled(ui, id, label, text, hint, false, None, fields::text)
}

/// The same for something that nobody should see.
pub fn password_field(
    ui: &mut Ui,
    id: Id,
    label: &str,
    text: &mut String,
    hint: &str,
    take_keyboard: bool,
) -> bool {
    let show = fields::password;
    labelled(ui, id, label, text, hint, take_keyboard, None, show)
}

#[allow(clippy::too_many_arguments, reason = "the functions above hide them")]
fn labelled(
    ui: &mut Ui,
    id: Id,
    label: &str,
    text: &mut String,
    hint: &str,
    take_keyboard: bool,
    selected: Option<usize>,
    show: fn(&mut Ui, Id, TextEdit) -> TextEditOutput,
) -> bool {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        note(ui, label);
        let edit = TextEdit::singleline(text)
            .hint_text(hint)
            .margin(Margin::symmetric(10, 7))
            // The keyboard stays here if something is wrong with the text.
            .return_key(None)
            .desired_width(f32::INFINITY);
        let response = show(ui, id, edit).response.response;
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

/// The first names in a box, unless there is only one, which the title tells.
pub fn name_list(ui: &mut Ui, names: &[String]) {
    const SHOWN: usize = 8;
    if names.len() < 2 {
        return;
    }
    let frame = Frame::new()
        .fill(palette(ui).raised)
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
            if !self.moves {
                ui.checkbox(&mut self.options.follow_links, t().follow_links);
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
            name_list(ui, &names);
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
    /// `name` is there at the beginning, and typing replaces it.
    pub fn new(kind: NameKind, dir: Location, name: String) -> Self {
        Self {
            kind,
            dir,
            text: name,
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
                    // The user does not want to change the archive that it is in.
                    let is_refused = error.kind == ErrorKind::Cancelled;
                    self.error = (!is_refused).then_some(error);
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
