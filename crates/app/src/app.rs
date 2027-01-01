//! The state of the program, and everything that changes it.

use crate::{
    archives::{self, Archives},
    background::Task,
    borrowed::{self, Borrowed, Reopen},
    clipboard::{self, Clipboard, Paste},
    crash,
    dragging::{DragOut, Dragged, Dragging, Pointer},
    drives::{Drive, Drives, Notify, Outcome, Provider, Wish},
    ending,
    favorites::{self, Favorite, Way},
    fetched::Fetched,
    fonts::{self, Fonts},
    format,
    i18n::{self, fill, t},
    icons::{self, Icons},
    jobs::{self, Jobs, Program, Then},
    keys::{self, Command, Keymap, Keys},
    launchers::{self, Made},
    network::{Network, Secret, Session, Site},
    orders::Orders,
    pane::{self, Pane},
    placing::{self, Desktop, Follower},
    playing::{self, Playing},
    plugins::{self, Done},
    programs, remarks,
    secrets::Secrets,
    settings::{FileIcons, Renaming, Settings, Storage, Theme, ThumbnailSize, View},
    source::{Item, Source},
    system,
    system_fonts::Region,
    system_menu::SystemMenu,
    tab::{Arrival, Row, Tab},
    theme,
    thumbnails::Thumbnails,
    toolbar::{self, Places, Problem},
    ui,
    ui::{
        Page, SlowNote,
        archive_options::ArchiveOptions,
        compare::File,
        connect::ConnectForm,
        dialogs::{Dialog, NameForm, NameKind, Open, RemoveForm, TransferForm, describe},
        duplicates::DuplicatesPage,
        editor::Editor,
        extract::{Chosen, ExtractForm},
        favorite::FavoriteForm,
        files::naming::Naming,
        open_with::OpenWith,
        pack::{How, Order, PackForm},
        properties::Properties,
        question::QuestionForm,
        rename::RenamePage,
        report::Report,
        search::SearchPage,
        settings::{Category, SettingsPage, Sources},
        sidebar::Place,
        sync::SyncPage,
        toasts::Toasts,
        trash::{PurgeForm, TrashPage},
        unfinished::UnfinishedPage,
        unlock::UnlockForm,
        viewer::{QuickView, Series, Viewer},
        zoom::{self, Zoom},
    },
    unfinished::{Found, Notes},
    visits::{Visit, Visits},
    watcher::Watcher,
};
use egui::{
    CentralPanel, Context, DragAndDrop, Event, Frame, Key, Margin, Modifiers, Panel, Rect, Ui,
    ViewportCommand,
};
use ferro_core::{
    Location,
    compare::compare,
    jobs::{Action, CopyOptions, Transfer},
    pattern::Pattern,
    rename::Rule,
    search::Measure,
    sort::Column,
    sync::Pair,
};
use ferro_plugin::{FileMode, host};
use ferro_temporary::Store;
use ferro_vfs::{Caps, Entry, ErrorKind, LocalFs, VPath, Vfs, VfsError};
use ferro_volumes::Protection;
use std::{
    collections::{BTreeMap, HashSet},
    env::consts::DLL_SUFFIX,
    ffi::OsString,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use together::Together;

mod checksums;
mod comparing;
mod history;
mod links;
mod listing;
mod parts;
mod together;

const SETTINGS: &str = "settings.json";
/// What the program notices by itself.
const STATE: &str = "state.json";
const HISTORY: &str = "history.json";

/// What a part of the window wants to happen.
pub enum Act {
    Run(Command),
    Activate(usize),
    /// Shows a folder in the active pane.
    GoHere(Location),
    /// Puts an item of the toolbar in front of another one, or at the end.
    MoveButton(usize, usize),
    /// Makes buttons of files that were dropped in front of an item of the toolbar.
    AddButtons(Arc<Dragged>, usize),
    /// Starts another program, see [`toolbar::arguments`].
    StartProgram(String),
    NewTabHere(Location),
    /// A folder above the one that a pane shows.
    GoToPlace(usize, Location),
    /// A folder that the user typed.
    GoToText(usize, String),
    NewTab(usize, Location),
    SelectTab(usize, usize),
    CloseTab(usize, usize),
    /// Locks a tab, or unlocks it.
    LockTab(usize, usize),
    AskTabName(usize, usize),
    NameTab(usize, usize, String),
    /// Puts a tab in front of another one, maybe on the other side.
    MoveTab {
        from: (usize, usize),
        to: (usize, usize),
    },
    Sort(usize, Column),
    EndFilter(usize),
    /// Ends going to another folder.
    StopLoading(usize),
    /// Shows a favourite in a pane, or in a new tab of it.
    OpenFavorite(usize, Favorite, bool),
    AddFavorite(Favorite),
    /// By its place in the list.
    RemoveFavorite(usize),
    /// Puts one in front of another one.
    MoveFavorite(usize, usize),
    /// Asks for its name and its folder.
    EditFavorite(Favorite),
    /// Puts the second one in place of the first one.
    ChangeFavorite(Favorite, Favorite),
    Drive(Drive, Wish),
    AskUnlock(Drive),
    /// With the password.
    Unlock(Drive, String),
    /// Files were dropped somewhere.
    Dropped(Arc<Dragged>, Location),
    MarkPattern(Pattern, bool),
    /// Connects to a saved server.
    OpenSite(Site),
    EditSite(Site),
    AskForget(Site),
    ForgetSite(u64),
    SaveSite(Site, Option<Secret>),
    /// Opens a page in the browser.
    Browse(String),
    /// With the folder to go to, and what to look for there, if it is not the usual one.
    Connected(Session, Option<(VPath, Option<String>)>),
    /// All rules for renaming that shall be there next time.
    SaveRules(Vec<Renaming>),
    /// The rule for renaming that is there first next time.
    KeepRule(Rule),
    /// Whether both sides are next to each other when folders are synchronised.
    ShowSides(bool),
    /// Goes to a place from the history.
    Revisit(Visit),
    /// Whether the history stays until the program is started again.
    KeepHistory(bool),
    ForgetVisits,
    /// Every folder gets the usual order.
    ForgetOrders,
    /// Asks before something stops that is being played.
    Disconnect(u64),
    DisconnectNow(u64),
    Start(Action),
    /// Makes an archive.
    Pack(Box<Order>),
    /// A folder has something new.
    Created(Location, String),
    /// Items of a folder or below it have new paths, see [`Tab::follow`].
    Renamed(Location, Vec<(VPath, VPath)>),
    View(Series),
    OpenWith(Location, Program),
    /// Opens a copy of a file, even if the program could do without.
    OpenCopy(Location, Program),
    /// Shows the menu of the system for what is chosen in a pane.
    SystemMenu(usize),
    /// Whether the changes of another program should go to the server.
    Upload(u64, bool),
    /// Opens a copy that another program has changed, or the original without a number.
    Reopen(Option<u64>, Location, Program),
    /// The user went to this file in the viewer.
    Seen(Location),
    OpenEditor(Location, Entry),
    /// Leaves the page and puts the cursor on a file of a folder.
    ShowFile(Location, String),
    /// Leaves the page and lists items from below a folder.
    /// Some of them can be marked.
    ShowPlaces(Location, Vec<VPath>, HashSet<VPath>),
    /// Shows how two files differ.
    CompareFiles(Pair<File>),
    /// Something that is only possible after archives were found.
    WithArchives(Box<dyn FnOnce(&mut Archives) -> Act>),
    /// Opens an archive anew with these values for its fields.
    ChooseForArchive(Location, BTreeMap<String, String>),
    ClosePage,
    /// A file has other contents.
    Changed(Location),
    Complain(String, String),
    Set(Box<Settings>),
    SetProxyPassword(String),
    InstallPlugin(PathBuf),
    /// With the name of the plugin.
    AskRemovePlugin(PathBuf, String),
    AskPurge(PurgeForm),
    RemovePlugin(PathBuf),
    OpenSettings(Category),
    ChangeKeys(keys::Changes),
    SetThumbnailSize(ThumbnailSize),
    /// Makes texts larger or smaller, but not the interface.
    ZoomTexts(Zoom),
    QuitNow,
}

/// Which menu a right click opens.
#[derive(Clone, Copy)]
pub enum PaneMenu {
    Item,
    Folder,
}

/// What the parts of the window may look at.
pub struct Shared<'a> {
    pub settings: &'a Settings,
    pub drives: &'a Drives,
    pub network: &'a Network,
    pub archives: &'a Archives,
    pub places: &'a [Place],
    /// The pane that has the keyboard.
    pub active: usize,
    /// Its folder, or the archive that it shows.
    pub here: Location,
    /// How that is shown.
    pub view: View,
    /// Whether it shows the files of all subfolders.
    pub is_flat: bool,
    pub has_quick_view: bool,
    /// Whether the frame began with an open menu. A click elsewhere closes it.
    pub has_menu: bool,
    /// Whether the system has a menu for files.
    pub has_system_menu: bool,
    /// Whether both panes change folders together.
    pub is_together: bool,
    /// The pane whose filter has been opened.
    pub filtering: Option<usize>,
}

/// How a run of the program differs from others.
pub struct Options {
    pub storage: Storage,
    /// Folders for the panes instead of those of the last run.
    pub folders: Vec<PathBuf>,
    pub drives: Box<dyn FnOnce(Notify) -> Arc<dyn Provider>>,
    pub plugins: plugins::Folders,
    /// Decides about temporary files.
    pub temporary: Arc<Store>,
    /// Knows which files are not complete. `None` if nobody can remember that.
    pub unfinished: Option<Arc<Notes>>,
    pub secrets: Arc<dyn Secrets>,
    pub programs: Arc<dyn programs::Provider>,
    /// `None` if files cannot be dragged to other programs.
    pub drag_out: Option<Box<dyn DragOut>>,
    /// Knows where the mouse is while other programs drag files.
    pub pointer: Option<Pointer>,
    /// `None` if the system has no menu for files.
    pub system_menu: Option<Box<dyn SystemMenu>>,
    /// `None` if the system has no icons for files.
    pub icons: Option<icons::Start>,
    /// `None` if the system has nothing to say about files.
    pub remarks: Option<remarks::Start>,
    /// Knows where the window is.
    pub window: Option<Box<dyn Desktop>>,
    /// Whether to use the clipboard of the desktop, and its fonts for missing characters.
    pub desktop: bool,
    /// The fonts to choose from.
    pub fonts: fonts::Place,
}

pub struct App {
    context: Context,
    storage: Storage,
    pub settings: Settings,
    /// As they are on the disk.
    saved: Settings,
    visits: Visits,
    /// Whether they are not on the disk like this.
    is_history_new: bool,
    pub panes: [Pane; 2],
    orders: Orders,
    pub active: usize,
    pub drives: Drives,
    pub network: Network,
    places: Vec<Place>,
    /// Letters of all drives that were there at some time. Only for Windows.
    seen_drives: HashSet<String>,
    watcher: Watcher,
    thumbnails: Thumbnails,
    icons: Icons,
    remarks: remarks::Source,
    clipboard: Clipboard,
    pub jobs: Jobs,
    pub archives: Archives,
    dialogs: Vec<Open>,
    last_dialog: u64,
    toasts: Toasts,
    /// The last one covers everything else.
    pages: Vec<Box<dyn Page>>,
    /// The last search, to look at its results again.
    search: Option<Box<SearchPage>>,
    filtering: Option<usize>,
    /// Whether the filter gets the keyboard as soon as it is there. Programs that read the
    /// screen aloud may only hear of fields that are drawn.
    wants_filter: bool,
    /// Whether the panes change folders together.
    together: Option<Together>,
    /// In the place of the pane that is not active.
    quick_view: Option<QuickView>,
    /// Folders whose size is being counted: pane, folder of the tab, key.
    measures: Vec<(usize, Location, String, Measure)>,
    /// Files for which the system asks the user for a program.
    choices: Vec<(PathBuf, Task<()>)>,
    /// Files that become buttons, with the place of these in the toolbar.
    new_buttons: Vec<(usize, Task<Made>)>,
    borrowed: Borrowed,
    pub playing: Playing,
    keymap: Arc<Keymap>,
    /// What it was made of.
    keymap_changes: keys::Changes,
    programs: Arc<dyn programs::Provider>,
    drag_out: Option<Box<dyn DragOut>>,
    system_menu: Option<Box<dyn SystemMenu>>,
    /// The frame in which the user wanted it, and the files for it.
    menu_files: Option<(u64, Vec<PathBuf>)>,
    follower: Follower,
    /// See [`Shared::has_menu`].
    has_menu: bool,
    /// Whether something was dragged over the edge of the window.
    is_leaving: bool,
    /// Whether other programs can take what the user is dragging.
    has_left: bool,
    fonts: Fonts,
    /// Whether the V key was seen going down, see [`App::paste_key`].
    v_is_down: bool,
    pasted: bool,
    may_quit: bool,
    /// Whether the user knows how the last run ended.
    has_told_of_ending: bool,
    has_told_of_settings: bool,
    temporary: Arc<Store>,
    /// Finds out whether other programs have left any.
    unfinished: Option<(Arc<Notes>, Task<Found>)>,
    /// Files that somebody wanted to look into before the plugins were there, with the pane
    /// and what is wrong if they are no archives.
    early: Vec<(usize, Location, VfsError)>,
}

impl App {
    pub fn new(context: &Context, options: Options) -> Self {
        let mut settings: Settings = options.storage.load(SETTINGS);
        i18n::set_language(settings.language);
        theme::install(context);
        Dragging::install(context, options.pointer);
        context.set_theme(egui::ThemePreference::from(settings.theme));
        ui::dialogs::set_main_button(context, settings.main_button);
        // Its steps would be others.
        context.options_mut(|options| {
            options.zoom_with_keyboard = false;
            options.input_options.max_double_click_delay = system::double_click_time();
        });
        settings.zoom = Zoom::To(settings.zoom).apply(zoom::INTERFACE, 1.0);
        context.set_zoom_factor(settings.zoom);
        settings.text_zoom = Zoom::To(settings.text_zoom).apply(zoom::TEXTS, 1.0);
        zoom::set_texts(context, settings.text_zoom);

        let window = settings.last_window();
        let state = options.storage.load(STATE);
        let orders = Orders::new(settings.usual_order, settings.keep_orders, state);
        options.temporary.choose(settings.temporary());
        let archives = Archives::new(context, options.temporary.clone());
        let unfinished = options.unfinished.map(|notes| {
            let found = notes.clone();
            let look = Task::start(context, move || Ok(found.look()));
            (notes, look)
        });
        archives.choose(&settings);
        let pane = |index: usize| {
            let tabs = &window.panes[index];
            let start = options.folders.get(index).map(|folder| {
                let path = std::path::absolute(folder);
                LocalFs::from_native(path.as_ref().unwrap_or(folder))
            });
            Pane::new(tabs, start, settings.show_hidden, &orders, context)
        };
        Self {
            panes: [pane(0), pane(1)],
            orders,
            active: window.active_pane.min(1),
            drives: Drives::new(context, options.drives),
            network: Network::new(
                plugins::Files::new(
                    options.plugins,
                    settings.plugins_off.keys().cloned().collect(),
                    context,
                ),
                options.storage.clone(),
                options.secrets,
                settings.proxy.clone(),
            ),
            places: ui::sidebar::places(),
            seen_drives: HashSet::new(),
            watcher: Watcher::new(context),
            thumbnails: Thumbnails::new(
                context,
                options
                    .storage
                    .cache()
                    .map(|cache| cache.join("thumbnails")),
                &settings,
            ),
            icons: Icons::new(context, options.icons),
            remarks: remarks::Source::new(context, options.remarks),
            clipboard: Clipboard::new(options.desktop),
            jobs: Jobs::new(settings.parallel_jobs),
            archives,
            dialogs: Vec::new(),
            last_dialog: 0,
            toasts: Toasts::default(),
            pages: Vec::new(),
            search: None,
            filtering: None,
            wants_filter: false,
            together: None,
            quick_view: None,
            has_menu: false,
            measures: Vec::new(),
            choices: Vec::new(),
            new_buttons: Vec::new(),
            borrowed: Borrowed::default(),
            playing: Playing::default(),
            keymap: Arc::default(),
            keymap_changes: keys::Changes::new(),
            programs: options.programs,
            drag_out: options.drag_out,
            system_menu: options.system_menu,
            menu_files: None,
            follower: Follower::new(&settings.window, options.window),
            is_leaving: false,
            has_left: false,
            fonts: Fonts::new(
                context,
                options.fonts,
                options
                    .desktop
                    .then(|| Region::of(&i18n::locale(settings.language))),
                [settings.interface_font.clone(), settings.text_font.clone()],
            ),
            v_is_down: false,
            pasted: false,
            may_quit: false,
            has_told_of_ending: false,
            has_told_of_settings: false,
            temporary: options.temporary,
            early: Vec::new(),
            unfinished,
            context: context.clone(),
            visits: options.storage.load(HISTORY),
            is_history_new: false,
            storage: options.storage,
            saved: settings.clone(),
            settings,
        }
    }

    /// Draws the window and does what the user wants.
    pub fn show(&mut self, ui: &mut Ui) {
        let context = self.context.clone();
        self.has_menu = egui::Popup::is_any_open(&context) || ui::fields::has_menu(&context);
        ui::fields::keys(&context);
        ending::forget();
        // Not in the first frame, since the window may fail to appear.
        if !self.has_told_of_ending && context.cumulative_frame_nr() > 0 {
            self.has_told_of_ending = true;
            let crash = crash::take(&self.storage).map(Dialog::Crash);
            let ending = ending::take(&self.storage).map(Dialog::Ending);
            // A report says more about it.
            if let Some(dialog) = crash.or(ending) {
                self.open_dialog(dialog);
            }
        }
        self.poll();
        let has_system_icons = self.settings.file_icons == FileIcons::System;
        self.icons.show_in_lists(has_system_icons);
        let settings = &self.settings;
        self.remarks
            .show(settings.file_hints && settings.system_hints);
        self.show_system_menu();
        self.follow_changed_keys();
        let mut acts = Vec::new();
        if let Some(page) = self.pages.last_mut() {
            let color = theme::palette(ui).surface;
            let frame = Frame::new().fill(color);
            let panel = CentralPanel::default().frame(frame);
            let shortage = page.place().and_then(|place| self.archives.shortage(place));
            if let Some(shortage) = shortage {
                let note = SlowNote::new(ui, &shortage, ui.available_width() - 28.0);
                Panel::bottom("slow")
                    .exact_size(note.height())
                    .frame(frame.inner_margin(Margin::symmetric(14, 0)))
                    .show_inside(ui, |ui| {
                        let area = ui.available_rect_before_wrap();
                        note.show(ui, area, &mut acts);
                    });
            }
            let _busy = ferro_memory::doing(page.doing());
            panel.show_inside(ui, |ui| page.show(ui, &mut acts));
        } else {
            self.keys(ui, &mut acts);
            self.dropped_files(ui);
            self.draw(ui, &mut acts);
            self.drag_to_others();
        }

        self.thumbnails.end_frame();

        let is_settings = |open: &Open| matches!(open.dialog, Dialog::Settings(_));
        self.jobs.is_put_off &= self.dialogs.iter().any(is_settings);
        let is_asking =
            !self.jobs.is_put_off && ui::jobs::question(&context, &mut self.jobs, &mut acts);
        let mut dialogs = std::mem::take(&mut self.dialogs);
        if !is_asking {
            let here = &self.panes[self.active].tab().location;
            let is_local = here.fs.caps().has(Caps::LOCAL);
            let here = is_local.then(|| format::location(here));
            let sources = Sources {
                here: here.as_deref(),
                kept_in: self.storage.folder(),
                temporary: &self.temporary,
                settings: &self.settings,
                orders: &self.orders,
                network: &self.network,
                fonts: &self.fonts,
                has_icons: self.icons.is_possible(),
                has_remarks: self.remarks.is_possible(),
            };
            dialogs.retain_mut(|open| open.show(&context, sources, &mut acts));
        }
        dialogs.append(&mut self.dialogs);
        self.dialogs = dialogs;
        self.icons.end_frame();
        self.remarks.end_frame();
        let below = match self.pages.is_empty() {
            true => ui::jobs::whole_height(&context, &self.jobs),
            false => 0.0,
        };
        self.toasts.show(&context, below, &mut acts);
        // Pages with texts have taken these keys already.
        if let Some(zoom) = zoom::keys(ui) {
            self.settings.zoom = zoom.apply(zoom::INTERFACE, self.settings.zoom);
            context.set_zoom_factor(self.settings.zoom);
        }

        if !acts.is_empty() {
            context.request_repaint();
        }
        for act in acts {
            self.act(act);
        }
        self.follower.follow(&context);
        self.close_request();
        self.save_settings();
    }

    /// Everything that has to happen before the program ends.
    pub fn end(&mut self) {
        self.remember_window();
        self.save_settings();
        if let Some(state) = self.orders.take_changes()
            && let Err(error) = self.storage.save(STATE, &state)
        {
            log::warn!("cannot save the orders of folders: {error}");
        }
        self.jobs.cancel_all();
        // It uses the window, which is closed after this.
        self.drag_out = None;
        // Fails on Windows as long as a program shows one of the files.
        self.borrowed.clear();
        self.playing = Playing::default();
    }

    // Drawing

    fn shared(&self) -> Shared<'_> {
        Shared {
            settings: &self.settings,
            drives: &self.drives,
            network: &self.network,
            archives: &self.archives,
            places: &self.places,
            active: self.active,
            here: self.panes[self.active].tab().location.outermost(),
            view: self.panes[self.active].tab().view(),
            is_flat: self.panes[self.active].tab().is_flat(),
            has_quick_view: self.quick_view.is_some(),
            has_menu: self.has_menu,
            has_system_menu: self.system_menu.is_some(),
            is_together: self.is_together(),
            filtering: self.filtering,
        }
    }

    fn draw(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let background = theme::palette(ui).background;
        let bar = |margin: Margin| Frame::new().fill(background).inner_margin(margin);
        if self.settings.toolbar {
            Panel::top("toolbar")
                .exact_size(44.0)
                .show_separator_line(false)
                .frame(bar(Margin::symmetric(8, 4)))
                .show_inside(ui, |ui| {
                    ui::toolbar::show(ui, &self.shared(), self.can_be_button(), acts)
                });
        } else {
            ui.add_space(8.0);
        }
        if self.settings.function_keys {
            Panel::bottom("function-keys")
                .exact_size(38.0)
                .show_separator_line(false)
                .frame(bar(Margin {
                    left: 8,
                    right: 8,
                    top: 4,
                    bottom: 6,
                }))
                .show_inside(ui, |ui| ui::bars::function_keys(ui, acts));
        }
        let jobs_height = ui::jobs::height(ui.ctx(), &self.jobs);
        if jobs_height > 0.0 {
            Panel::bottom("jobs")
                .exact_size(jobs_height)
                .show_separator_line(false)
                .frame(bar(Margin {
                    left: 8,
                    right: 8,
                    top: 0,
                    bottom: 4,
                }))
                .show_inside(ui, |ui| ui::jobs::show(ui, &mut self.jobs));
        }
        if self.settings.sidebar {
            Panel::left("sidebar")
                .default_size(208.0)
                .size_range(150.0..=360.0)
                .show_separator_line(false)
                .frame(bar(Margin {
                    left: 8,
                    right: 4,
                    top: 0,
                    bottom: 4,
                }))
                .show_inside(ui, |ui| ui::sidebar::show(ui, &self.shared(), acts));
        }
        let left = if self.settings.sidebar { 4 } else { 8 };
        let mut panes = Rect::NOTHING;
        CentralPanel::default()
            .frame(bar(Margin {
                left,
                right: 8,
                top: 0,
                bottom: 4,
            }))
            .show_inside(ui, |ui| {
                panes = ui.max_rect();
                self.draw_panes(ui, acts);
            });
        ui::jobs::show_over(ui, panes, &self.jobs);
    }

    fn draw_panes(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        const GAP: f32 = 8.0;
        let area = ui.available_rect_before_wrap();
        let split = &mut self.settings.window.split;
        let room = area.width() - GAP;
        let middle = area.left() + room * split.clamp(0.15, 0.85);
        let handle = Rect::from_x_y_ranges(middle..=middle + GAP, area.y_range());
        let response = ui.interact(handle, ui.id().with("split"), egui::Sense::click_and_drag());
        let response = response.on_hover_and_drag_cursor(egui::CursorIcon::ResizeHorizontal);
        if response.dragged() && room > 0.0 {
            *split = (*split + response.drag_delta().x / room).clamp(0.15, 0.85);
        }
        if response.double_clicked() {
            *split = 0.5;
        }
        let areas = [area.with_max_x(middle), area.with_min_x(middle + GAP)];
        let here = self.panes[self.active].tab().location.outermost();
        let view = self.panes[self.active].tab().view();
        let is_flat = self.panes[self.active].tab().is_flat();
        let shared = Shared {
            settings: &self.settings,
            drives: &self.drives,
            network: &self.network,
            archives: &self.archives,
            places: &self.places,
            active: self.active,
            here,
            view,
            is_flat,
            has_quick_view: self.quick_view.is_some(),
            has_menu: self.has_menu,
            has_system_menu: self.system_menu.is_some(),
            is_together: self.is_together(),
            filtering: self.filtering,
        };
        if let Some(quick_view) = &mut self.quick_view {
            let tab = self.panes[self.active].tab();
            quick_view.show(ui, areas[1 - self.active], tab, acts);
        }
        for (side, area) in areas.into_iter().enumerate() {
            if side != self.active && self.quick_view.is_some() {
                continue;
            }
            let pane = &mut self.panes[side];
            let thumbnails = &mut self.thumbnails;
            ui::pane::show(ui, area, side, pane, &shared, thumbnails, acts);
        }
    }

    // Input

    /// Whether something in front of the panes has the keyboard.
    fn is_covered(&self) -> bool {
        !self.dialogs.is_empty()
    }

    /// Uses the keys of the settings, and tells what is wrong with them.
    fn follow_changed_keys(&mut self) {
        if self.keymap_changes == self.settings.keys {
            return;
        }
        let (keymap, problems) = Keymap::new(&self.settings.keys);
        self.keymap = Arc::new(keymap);
        self.keymap.install(&self.context);
        self.keymap_changes = self.settings.keys.clone();
        let explain = |problem| match problem {
            // It may work in a newer version.
            keys::Problem::Unknown(name) => fill(t().unknown_command, &[&name]),
            keys::Problem::Unreadable(command, text) => {
                fill(t().unknown_keys, &[&command.title(), &text])
            }
            keys::Problem::Twice(keys, first, second) => {
                let keys = keys.show(&self.context);
                fill(
                    t().keys_used_twice,
                    &[&keys, &first.title(), &second.title()],
                )
            }
        };
        let lines: Vec<_> = problems.into_iter().map(explain).collect();
        if !lines.is_empty() {
            self.toasts
                .bad(t().keys_have_problems.into(), lines.join("\n"));
        }
    }

    fn keys(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let side = self.active;
        let list = ui::files::list_id(side);
        let filter = ui::pane::filter_id(side);
        if self.is_covered() || self.has_menu {
            ui.memory_mut(|memory| memory.surrender_focus(list));
            return;
        }
        if self.panes[side].tab().naming.is_some() {
            // The field takes what it needs. Nothing else is meant now.
            return;
        }
        if std::mem::take(&mut self.wants_filter) {
            ui.memory_mut(|memory| memory.request_focus(filter));
        }
        let focused = ui.memory(|memory| memory.focused());
        if focused.is_none() || focused == Some(ui::files::list_id(1 - side)) {
            ui.memory_mut(|memory| memory.request_focus(list));
        } else if focused != Some(list) && focused != Some(filter) {
            return;
        }
        let typing = focused == Some(filter);
        if let Some(quick_view) = self.quick_view.as_mut().filter(|_| !typing) {
            quick_view.keys(ui, acts);
        }
        let events = ui.input_mut(|input| std::mem::take(&mut input.events));
        let mut rest = Vec::new();
        for event in events {
            if !self.key(ui, &event, typing, acts) {
                rest.push(event);
            }
        }
        ui.input_mut(|input| input.events = rest);
    }

    /// Reacts to one event. Returns whether it is dealt with.
    fn key(&mut self, ui: &Ui, event: &Event, typing: bool, acts: &mut Vec<Act>) -> bool {
        if !typing && self.is_swallowed_paste(event) {
            let paste = Keys::Press(Modifiers::COMMAND, Key::V);
            acts.extend(self.keymap.command(paste).map(Act::Run));
            return true;
        }
        let held = ui.input(|input| input.modifiers);
        if let Some(command) = self.keymap.command_of(event, held, typing) {
            acts.push(Act::Run(command));
            return true;
        }
        let tab = self.panes[self.active].tab_mut();
        match event {
            Event::Key {
                key: Key::Escape,
                pressed: true,
                ..
            } => {
                if tab.destination().is_some() {
                    tab.stop_loading();
                } else if typing || !tab.filter().is_empty() || self.filtering.is_some() {
                    acts.push(Act::EndFilter(self.active));
                } else {
                    tab.unmark_all();
                }
                true
            }
            Event::Key {
                key: Key::Space,
                pressed: true,
                modifiers,
                ..
            } if !typing && modifiers.is_none() => {
                self.mark_and_measure();
                true
            }
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                let moves_in_text = [Key::Home, Key::End, Key::ArrowLeft, Key::ArrowRight];
                let is_text_key = moves_in_text.contains(key) || modifiers.shift;
                !(typing && is_text_key) && ui::files::navigate(tab, *key, *modifiers)
            }
            // Typing starts a filter.
            Event::Text(text) if !typing && text != " " => {
                let filter = tab.filter().to_owned() + text;
                let id = ui::pane::filter_id(self.active);
                ui.memory_mut(|memory| memory.request_focus(id));
                let end = filter.chars().count();
                ui::pane::select(ui, id, end, end);
                tab.set_filter(filter);
                self.filtering = Some(self.active);
                true
            }
            _ => false,
        }
    }

    /// Finds out that the user pressed Ctrl+V, maybe to paste files. The library
    /// for windows swallows it if there is no text in the clipboard, but still
    /// tells when the key goes up.
    fn is_swallowed_paste(&mut self, event: &Event) -> bool {
        match event {
            Event::Paste(_) => {
                self.pasted = true;
                false
            }
            Event::Key {
                key: Key::V,
                pressed,
                ..
            } => {
                if *pressed {
                    self.v_is_down = true;
                    return false;
                }
                let is_swallowed = !self.v_is_down && !self.pasted;
                self.v_is_down = false;
                self.pasted = false;
                is_swallowed
            }
            _ => false,
        }
    }

    /// Goes on with dragging outside of the window.
    fn drag_to_others(&mut self) {
        let was_leaving = std::mem::take(&mut self.is_leaving);
        let Some(system) = &self.drag_out else { return };
        let context = &self.context;
        let (is_down, pointer) =
            context.input(|input| (input.pointer.primary_down(), input.pointer.latest_pos()));
        // Others may already know about the files while the window goes on.
        self.has_left &= is_down;
        let dragged = DragAndDrop::payload::<Dragged>(context);
        let Some(Dragged::Side(side)) = dragged.as_deref() else {
            return;
        };
        let is_outside = pointer.is_some_and(|place| !context.content_rect().contains(place));
        if !is_down || !is_outside || self.has_left {
            return;
        }
        if !was_leaving {
            // On Windows, the window stands still from then on, so it has to be drawn
            // without what follows the pointer before.
            self.is_leaving = true;
            return context.request_repaint();
        }
        let tab = self.panes[*side].tab();
        let paths = tab.chosen_paths().into_iter();
        let native = paths.map(|path| tab.location.fs.native_path(&path));
        // Other programs cannot reach files on servers.
        if let Some(files) = native.collect::<Option<Vec<_>>>() {
            self.has_left = true;
            system.drag(files, context);
        }
    }

    /// Files that other programs dropped somewhere in the window. If it is known where, they
    /// are dragged across it like those of the panes.
    fn dropped_files(&mut self, ui: &Ui) {
        let files: Vec<PathBuf> = ui.input(|input| {
            let dropped = input.raw.dropped_files.iter();
            dropped.filter_map(|file| file.path.clone()).collect()
        });
        if files.is_empty() || self.is_covered() {
            return;
        }
        self.receive(&files, self.panes[self.active].tab().location.clone());
    }

    fn receive(&mut self, files: &[PathBuf], to: Location) {
        let items = clipboard::from_native(files);
        let from = pane::local(items[0].parent().unwrap_or_else(VPath::root));
        if self.is_fixed_place(&to) {
            return;
        }
        let form = TransferForm::new(false, from, items, to, self.settings.copying());
        self.open_dialog(Dialog::Transfer(form));
    }

    // Changes from outside

    fn poll(&mut self) {
        let context = self.context.clone();
        if let Some([interface, texts]) = self.fonts.poll(&context) {
            self.settings.interface_font = interface;
            self.settings.text_font = texts;
        }
        for side in 0..2 {
            // No matter how the user came there.
            self.wake(side);
            for index in 0..self.panes[side].tabs.len() {
                self.poll_tab(side, index);
            }
        }
        self.keep_together();
        // Not in place of something else that the user looks at.
        if self.pages.is_empty()
            && let Some((notes, look)) = &self.unfinished
            && let Some(found) = look.poll()
        {
            let notes = notes.clone();
            self.unfinished = None;
            if let Some(found) = found.ok().filter(|found| !found.is_empty()) {
                self.pages.push(Box::new(UnfinishedPage::new(notes, found)));
            }
        }
        let tabs = self.panes.iter().flat_map(|pane| &pane.tabs);
        let tabs = tabs.filter(|tab| !tab.is_waiting());
        let places = tabs.flat_map(Tab::places);
        let shown = places.chain(self.pages.iter().flat_map(|page| page.places()));
        self.archives.close_unused(shown);
        for outcome in self.drives.poll(&context) {
            self.drive_done(outcome);
        }
        self.leave_lost_drives();
        let is_changing = |open: &Open| matches!(open.dialog, Dialog::Settings(_));
        if !self.dialogs.iter().any(is_changing) {
            self.network.keep_proxy_password(&context);
        }
        for error in self.network.poll() {
            let title = t().password_problem.to_owned();
            self.toasts.failed(title, &error);
        }
        match self.network.poll_plugins(&context) {
            Some(Done::Installed((path, plugin))) => {
                let manifest = &plugin.manifest;
                let name = manifest.name.get(t().code);
                let title = fill(t().plugin_installed, &[&name, &manifest.version]);
                self.toasts.good(title);
                // Whoever installs it wants to use it.
                let name = host::short_name(&path).unwrap_or_default();
                if self.settings.plugins_off.remove(name).is_some() {
                    let off = self.settings.plugins_off.keys().cloned().collect();
                    self.network.files.set_off(off, &context);
                }
            }
            Some(Done::NotRemoved(error)) => {
                let title = t().plugin_not_removed.to_owned();
                self.toasts.failed(title, &error);
            }
            Some(Done::Found) => {
                self.archives.set_plugins(self.network.files.loaded());
                for (side, file, error) in std::mem::take(&mut self.early) {
                    match self.archives.enclosed(&file) {
                        Some(inside) => self.go(side, inside),
                        None => self.cannot_open(&file, &error),
                    }
                }
            }
            None => {}
        }
        while let Some(asked) = self.archives.question() {
            self.open_dialog(Dialog::Question(QuestionForm::new(asked)));
        }
        for finished in self.jobs.poll(&context) {
            let touched = finished.action.touched();
            self.reload_where(|tab| jobs::is_touched(&touched, tab));
            self.drives.refresh();
            for page in &mut self.pages {
                page.job_ended(&finished.action, &context);
            }
            if let Action::Check(archives) = &finished.action
                && finished.success
            {
                self.report_check(archives, &finished.problems, finished.items);
            }
            match &finished.action {
                Action::Sync { .. } if finished.success => {
                    self.toasts.good(t().synced.to_owned());
                }
                Action::Verify(proofs) if finished.success => {
                    self.report_proofs(proofs, &finished.problems, finished.items);
                }
                Action::Change { items, .. } if finished.success => {
                    self.report_changes(items, &finished.problems, finished.items);
                }
                Action::List(list) if finished.success => {
                    // The user may have chosen another name for the file on the way.
                    let folder = list.to.above().map(|(folder, _)| format::location(&folder));
                    let text = fill(
                        t().list_written,
                        &[&finished.items, &folder.unwrap_or_default()],
                    );
                    self.toasts.good(text);
                }
                Action::Sum { kind, save, .. } => {
                    self.report_sums(*kind, save, &finished.sums);
                }
                _ => {}
            }
            match finished.then {
                Then::Open {
                    copy,
                    folder,
                    place,
                    looking,
                    programs,
                } if finished.success => {
                    self.borrowed.add(place, copy.clone(), folder, looking);
                    for program in &programs {
                        self.start_with(&copy, program);
                    }
                }
                Then::Packed(file, values) if finished.success => {
                    let fs = self.archives.created(file, values);
                    // The old archive may have been shown.
                    self.reload_where(|tab| Arc::ptr_eq(&tab.location.fs, &fs));
                }
                Then::Returned(loan) => self.borrowed.returned(loan, finished.success, &context),
                _ => {}
            }
        }
        for (loan, upload) in self.borrowed.poll() {
            self.jobs.start(upload, Then::Returned(loan), &context);
        }
        for reopen in self.borrowed.poll_wishes() {
            match reopen {
                Reopen::Copy(copy, program) => self.start_with(&copy, &program),
                Reopen::Fetch(place, program) => self.fetch_and_open(place, program),
                Reopen::Ask(loan, place, program) => {
                    self.open_dialog(Dialog::Reopen(loan, place, program));
                }
            }
        }
        let is_wanted = self.settings.play_from_servers;
        for outcome in self.playing.poll(is_wanted, &*self.programs, &context) {
            match outcome {
                playing::Outcome::Copy(place, program) => self.fetch_and_open(place, program),
                playing::Outcome::Unstarted(program, error) => {
                    let title = fill(t().cannot_run, &[&program.name]);
                    self.toasts.failed(title, &error.into());
                }
                playing::Outcome::Stopped(place, program, trouble) => {
                    let is_same = |open: &Open| matches!(&open.dialog, Dialog::Unplayed(at, ..) if *at == place);
                    // Players have more than one connection.
                    if !self.dialogs.iter().any(is_same) {
                        self.open_dialog(Dialog::Unplayed(place, program, trouble));
                    }
                }
            }
        }
        self.poll_measures();
        self.poll_choices();
        self.poll_buttons();
        self.watch();
    }

    /// Reads the folder of a tab of the last time, now that somebody sees it.
    fn wake(&mut self, side: usize) {
        let tab = self.panes[side].tab_mut();
        if tab.is_unseen() && tab.is_in_archive() {
            // Only plugins know what an archive is.
            if self.network.files.is_busy() {
                return;
            }
            tab.enter(self.archives.enclosed(&tab.location));
            self.archives.be_quiet(&tab.location, true);
        }
        tab.wake(&self.context);
    }

    /// Does whatever a tab of the last time waits for.
    fn try_again(&mut self, side: usize) {
        let tab = self.panes[side].tab_mut();
        if tab.is_unseen() {
            return self.wake(side);
        }
        if tab.is_offline() {
            let visit = tab.visit();
            self.activate(side);
            return self.revisit(visit);
        }
        self.archives.be_quiet(&tab.location, false);
        tab.try_again(&self.context);
    }

    fn poll_tab(&mut self, side: usize, index: usize) {
        let context = self.context.clone();
        let tab = &mut self.panes[side].tabs[index];
        if let Some((to, _)) = tab.destination() {
            let copied = self.archives.progress(to);
            tab.set_copied(copied);
        }
        let is_going = tab.destination().is_some();
        let is_from_last_time = tab.is_from_last_time();
        let arrival = tab.poll();
        if is_from_last_time && matches!(arrival, Some(Arrival::Loaded)) {
            self.archives.be_quiet(&tab.location, false);
        }
        if is_going && matches!(arrival, Some(Arrival::Loaded)) && !tab.is_mixed() {
            let place = tab.location.clone();
            self.orders.used(&place);
            self.visited(&place, false);
        }
        if let Some(Arrival::Failed(location, error)) = &arrival
            && self.cannot_follow(side, index, location, error)
        {
            return;
        }
        let tab = &mut self.panes[side].tabs[index];
        match arrival {
            Some(Arrival::Failed(location, error)) => {
                let is_file = matches!(error.kind, ErrorKind::NotADirectory | ErrorKind::NotFound);
                if is_file
                    && (!tab.is_loaded || location != tab.location)
                    && let Some(inside) = self.archives.enclosed(&location)
                {
                    if tab.is_from_last_time() && location == tab.location {
                        self.archives.be_quiet(&inside, tab.is_unseen());
                        tab.enter(Some(inside.clone()));
                    }
                    return tab.go(inside, None, &context);
                }
                if tab.wait(&location, &error) {
                    self.archives.be_quiet(&location, false);
                    return;
                }
                if let Some(refuge) = tab.refuge(&location, &error) {
                    let is_known = tab.is_fleeing();
                    tab.flee(refuge, &context);
                    if is_known {
                        return;
                    }
                } else if !tab.is_loaded && !tab.is_from_last_time() {
                    // The first folder must show something.
                    tab.go(pane::local(pane::home()), None, &context);
                }
                if error.kind == ErrorKind::Cancelled || index != self.panes[side].active {
                    return;
                }
                if is_file && self.network.files.is_busy() {
                    self.early.push((side, location, error));
                } else {
                    self.cannot_open(&location, &error);
                }
            }
            Some(Arrival::Loaded) if self.filtering == Some(side) => {
                let is_empty = self.panes[side].tab().filter().is_empty();
                if is_empty && self.panes[side].tab().destination().is_none() {
                    self.filtering = None;
                }
            }
            _ => {}
        }
    }

    fn cannot_open(&mut self, location: &Location, error: &VfsError) {
        let title = fill(t().cannot_open, &[&format::location(location)]);
        let is_unknown = error.kind == ErrorKind::Unsupported
            && error.message.is_empty()
            && location.file().is_some();
        match is_unknown {
            true => self.toasts.bad(title, t().not_an_archive.to_owned()),
            false => self.toasts.failed(title, error),
        }
    }

    /// Follows changes in the folders on the screen.
    fn watch(&mut self) {
        let context = self.context.clone();
        let mut watched = HashSet::new();
        for pane in &mut self.panes {
            let tab = pane.tab_mut();
            if tab.is_waiting() {
                continue;
            }
            // An archive changes together with the folder that it is in.
            let folder = match tab.location.file() {
                Some(_) => tab.location.outermost().above().map(|(folder, _)| folder),
                None => Some(tab.location.clone()),
            };
            let folder = folder.and_then(|folder| folder.fs.native_path(&folder.path));
            let Some(folder) = folder else {
                continue;
            };
            // The folder itself is listed by its parent too, so it is taken here
            // only when it is time.
            if tab.may_reload() {
                if !tab.is_loading() && self.watcher.take_change(&folder) {
                    tab.look_again(&context);
                }
            } else {
                context.request_repaint_after(Duration::from_millis(300));
            }
            watched.insert(folder);
        }
        // Not every system tells about changes.
        let is_back = |event: &Event| *event == Event::WindowFocused(true);
        let mut has_changes = context.input(|input| input.events.iter().any(is_back));
        for folder in self.borrowed.folders().map(PathBuf::from) {
            has_changes |= self.watcher.take_change(&folder);
            watched.insert(folder);
        }
        self.watcher.watch(watched);
        if self.borrowed.take_unsure() || has_changes {
            self.ask_for_uploads();
        }
        if self.watcher.has_changes() {
            self.watcher.forget_others();
        }
    }

    /// Asks what should happen with files that other programs changed. Returns
    /// whether there are any.
    fn ask_for_uploads(&mut self) -> bool {
        let changed = self.borrowed.take_changed();
        let has_changes = !changed.is_empty();
        for (loan, place) in changed {
            self.open_dialog(Dialog::Upload(loan, place));
        }
        has_changes
    }

    fn reload_where(&mut self, condition: impl Fn(&Tab) -> bool) {
        for tab in self.panes.iter_mut().flat_map(|pane| &mut pane.tabs) {
            if !tab.is_waiting() && condition(tab) {
                tab.reload(&self.context);
            }
        }
    }

    /// The window stands still while the menu of the system is open. Its own menu has to be
    /// gone from the screen by then, which takes a whole frame.
    fn show_system_menu(&mut self) {
        let frame = self.context.cumulative_frame_nr();
        let is_ready = |(since, _): &mut (u64, Vec<PathBuf>)| frame > *since + 1;
        let Some((_, files)) = self.menu_files.take_if(is_ready) else {
            if self.menu_files.is_some() {
                self.context.request_repaint();
            }
            return;
        };
        let Some(menu) = &self.system_menu else {
            return;
        };
        if let Err(error) = menu.show(&files) {
            log::warn!("cannot show the menu of the system: {error}");
            let title = t().menu_of_system.to_owned();
            self.toasts.failed(title, &error.into());
        }
        // Not every drive tells about changes.
        self.reload_where(|tab| tab.location.fs.caps().has(Caps::LOCAL));
    }

    /// Whether something that is being dragged from a list can be in the toolbar.
    fn can_be_button(&self) -> bool {
        let dragged = DragAndDrop::payload(&self.context);
        let Some(Dragged::Side(side)) = dragged.as_deref() else {
            // What others drag is known when they drop it.
            return dragged.is_some();
        };
        let tab = self.panes[*side].tab();
        let can_be = |item: &&Item| launchers::is_possible(item);
        let mut chosen = tab.chosen().into_iter().filter(can_be);
        // Other computers and archives are the same for all items.
        chosen
            .next()
            .is_some_and(|item| tab.is_known_to_others(Some(item)))
    }

    /// Turns dropped files into buttons.
    fn add_buttons(&mut self, dragged: &Dragged, to: usize) {
        let side = match dragged {
            Dragged::Side(side) => *side,
            Dragged::Others(files) => return self.make_buttons(files.clone(), to),
        };
        let tab = self.panes[side].tab();
        let chosen = tab.chosen().into_iter();
        let files = chosen.filter(|item| launchers::is_possible(item));
        let files = files.map(|item| tab.place(item));
        let files: Vec<_> = files
            .filter_map(|place| place.fs.native_path(&place.path))
            .collect();
        self.make_buttons(files, to);
    }

    fn make_buttons(&mut self, files: Vec<PathBuf>, to: usize) {
        let work = Task::start(&self.context, move || Ok(launchers::make(&files)));
        self.new_buttons.push((to, work));
    }

    fn poll_buttons(&mut self) {
        let mut all = Vec::new();
        self.new_buttons.retain(|(to, work)| {
            let made = work.poll();
            let is_waiting = made.is_none();
            all.extend(made.and_then(Result::ok).map(|made| (*to, made)));
            is_waiting
        });
        for (to, made) in all {
            if !made.buttons.is_empty() {
                let mut items = self.settings.toolbar_items().to_vec();
                toolbar::add(&mut items, made.buttons, to);
                self.settings.set_toolbar_items(items);
            }
            if !made.others.is_empty() {
                let title = fill(t().no_button, &[&describe(&made.others)]);
                self.toasts.bad(title, t().only_launchers.to_owned());
            }
        }
    }

    fn poll_choices(&mut self) {
        let mut failures = Vec::new();
        self.choices.retain(|(file, choice)| match choice.poll() {
            None => true,
            Some(Ok(())) => false,
            Some(Err(error)) => {
                failures.push((file.clone(), error));
                false
            }
        });
        for (file, error) in failures {
            self.report_unopened(&file, &error);
        }
    }

    fn report_unopened(&mut self, file: &Path, error: &VfsError) {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let title = fill(t().cannot_open, &[&name]);
        self.toasts.failed(title, error);
    }

    fn poll_measures(&mut self) {
        let panes = &mut self.panes;
        self.measures.retain(|(side, folder, key, measure)| {
            let size = measure.size();
            let tab = panes[*side].tab_mut();
            if tab.location != *folder {
                return false;
            }
            if size.complete {
                tab.set_folder_size(key.clone(), size.bytes);
            }
            !size.complete
        });
    }

    fn drive_done(&mut self, outcome: Outcome) {
        let name = ui::sidebar::drive_name(&outcome.drive);
        match (outcome.wish, outcome.result) {
            (Wish::Open | Wish::Unlock, Ok(Some(path))) => {
                self.go(self.active, pane::local(path));
            }
            (Wish::Eject, Ok(_)) => self.toasts.good(fill(t().ejected, &[&name])),
            (_, Ok(_)) => {}
            (Wish::Unlock, Err(error)) if error.kind == ErrorKind::AuthFailed => {
                let form = UnlockForm::new(outcome.drive, true);
                self.open_dialog(Dialog::Unlock(form));
            }
            (wish, Err(error)) => {
                let is_protected = outcome.drive.volume.protection != Protection::None;
                let title = match wish {
                    Wish::Open => t().mount_failed,
                    Wish::Unlock => t().unlock_failed,
                    Wish::Unmount if is_protected => t().lock_failed,
                    Wish::Unmount => t().unmount_failed,
                    Wish::Eject => t().eject_failed,
                };
                let title = fill(title, &[&name]);
                self.toasts.failed(title, &error);
            }
        }
    }

    /// Leaves folders whose drive was unplugged.
    fn leave_lost_drives(&mut self) {
        // The system removes the folder too, so tabs notice when they reload.
        // Nothing to do unless that is not the case, as on Windows.
        if !cfg!(windows) {
            return;
        }
        let letters = self.drives.list.iter();
        let letters = letters.map(|drive| drive.volume.device.to_ascii_uppercase());
        let present: HashSet<_> = letters.collect();
        // Some drives cannot be described, so missing in the list says nothing.
        let exists = |location: &Location| {
            let letter = location.path.segments().next();
            letter.is_none_or(|letter| {
                let letter = letter.to_ascii_uppercase();
                present.contains(&letter) || !self.seen_drives.contains(&letter)
            })
        };
        let lost: Vec<_> = (0..2)
            .flat_map(|side| (0..self.panes[side].tabs.len()).map(move |index| (side, index)))
            .filter(|&(side, index)| {
                let tab = &self.panes[side].tabs[index];
                let place = tab.location.outermost();
                let is_idle = !tab.is_loading() && !tab.is_waiting();
                place.fs.caps().has(Caps::LOCAL) && is_idle && !exists(&place)
            })
            .collect();
        for (side, index) in lost {
            let tab = &mut self.panes[side].tabs[index];
            tab.flee(pane::local(pane::home()), &self.context);
        }
        self.seen_drives.extend(present);
    }

    // Wishes

    fn act(&mut self, act: Act) {
        let context = self.context.clone();
        match act {
            Act::Run(command) => self.run(command),
            Act::Activate(side) => self.activate(side),
            Act::GoHere(to) => self.go(self.active, to),
            Act::StartProgram(line) => self.start_program(&line),
            Act::NewTabHere(at) => self.new_tab(self.active, at),
            Act::GoToPlace(side, to) => {
                self.activate(side);
                self.go(side, to);
            }
            Act::GoToText(side, text) => {
                if let Some(to) = self.network.find(text.trim()) {
                    self.go(side, to);
                } else if let Some((site, secret)) = self.network.parse(&text, None) {
                    self.activate(side);
                    self.open_connect(ConnectForm::new(site, secret));
                } else {
                    let to = parse_location(&text, &self.panes[side].tab().location);
                    self.go(side, to);
                }
            }
            Act::NewTab(side, at) => self.new_tab(side, at),
            Act::SelectTab(side, index) => {
                self.panes[side].select(index);
                self.activate(side);
                self.came_back(side);
            }
            Act::CloseTab(side, index) => self.close_tab(side, index),
            Act::LockTab(side, index) => {
                if let Some(tab) = self.panes[side].tabs.get_mut(index) {
                    tab.is_locked = !tab.is_locked;
                }
            }
            Act::AskTabName(side, index) => self.ask_tab_name(side, index),
            Act::NameTab(side, index, name) => {
                if let Some(tab) = self.panes[side].tabs.get_mut(index) {
                    let name = name.trim();
                    let is_usual = name == ui::pane::usual_title(tab);
                    tab.label = if is_usual { "" } else { name }.to_owned();
                }
            }
            Act::MoveTab { from, to } => self.move_tab(from, to),
            Act::Sort(side, column) => {
                self.activate(side);
                self.panes[side].tab_mut().sort_by(column);
                self.follow_orders();
            }
            Act::StopLoading(side) => self.panes[side].tab_mut().stop_loading(),
            Act::EndFilter(side) => {
                self.panes[side].tab_mut().set_filter(String::new());
                self.filtering = None;
            }
            Act::OpenFavorite(side, favorite, is_new) => {
                self.open_favorite(side, favorite, is_new);
            }
            Act::AddFavorite(favorite) => self.settings.favorites.push(favorite),
            Act::RemoveFavorite(index) => {
                if index < self.settings.favorites.len() {
                    self.settings.favorites.remove(index);
                }
            }
            Act::MoveFavorite(from, to) => {
                favorites::shift(&mut self.settings.favorites, from, to);
            }
            Act::MoveButton(from, to) => {
                let mut items = self.settings.toolbar_items().to_vec();
                favorites::shift(&mut items, from, to);
                self.settings.set_toolbar_items(items);
            }
            Act::AddButtons(dragged, to) => self.add_buttons(&dragged, to),
            Act::EditFavorite(favorite) => {
                self.open_dialog(Dialog::Favorite(FavoriteForm::new(favorite)));
            }
            Act::ChangeFavorite(old, new) => {
                let mut favorites = self.settings.favorites.iter_mut();
                if let Some(favorite) = favorites.find(|known| **known == old) {
                    *favorite = new;
                }
            }
            Act::Drive(drive, wish) => self.start_drive(&drive, wish),
            Act::AskUnlock(drive) => {
                self.open_dialog(Dialog::Unlock(UnlockForm::new(drive, false)));
            }
            Act::Unlock(drive, password) => {
                self.drives.start(&drive, Wish::Unlock, password, &context);
            }
            Act::OpenSite(site) => {
                let plugin = self.network.plugin(&site.plugin);
                let manifest = plugin.map(|plugin| plugin.manifest.clone());
                self.open_connect(ConnectForm::quick(site, manifest.as_ref()));
            }
            Act::EditSite(site) => self.open_connect(ConnectForm::edit(site)),
            Act::AskForget(site) => self.open_dialog(Dialog::Forget(site)),
            Act::ForgetSite(site) => {
                let gone = Way::Connection(site);
                self.settings.favorites.retain(|known| known.way != gone);
                let result = self.network.forget(site, &context);
                self.report(result);
            }
            Act::SaveSite(site, secret) => {
                let result = self.network.save(site, secret, &context);
                self.report(result);
            }
            Act::Browse(address) => {
                if let Err(error) = self.programs.browse(&address) {
                    // Whoever knows the address can still go there.
                    let error = format::error(&error.into());
                    let details = format!("{address}\n{error}");
                    self.toasts.bad(t().no_browser.to_owned(), details);
                }
            }
            Act::SaveRules(rules) => self.settings.renaming = rules,
            Act::KeepRule(rule) => {
                self.settings.last_renaming = Some(rule).filter(|rule| *rule != Rule::default());
            }
            Act::ShowSides(on) => self.settings.sync_sides = on,
            Act::Revisit(visit) => self.revisit(visit),
            Act::ForgetOrders => {
                self.orders.forget_all();
                self.follow_orders();
            }
            Act::KeepHistory(keep) => {
                self.settings.keep_history = keep;
                self.is_history_new = true;
            }
            Act::ForgetVisits => {
                self.visits = Visits::default();
                self.is_history_new = true;
            }
            Act::Connected(session, to) => {
                self.disconnect(session.site.id);
                let is_anywhere = to.is_none();
                let (to, select) = match to {
                    Some((path, select)) => (Location::new(session.fs.clone(), path), select),
                    None => (session.home(), None),
                };
                for tab in self.panes.iter_mut().flat_map(|pane| &mut pane.tabs) {
                    tab.go_online(&session.fs, session.site.id);
                }
                self.network.add(session);
                // A tab that was waiting for this is read now.
                let tab = self.panes[self.active].tab();
                if !tab.is_unseen() || !(is_anywhere || tab.location == to) {
                    self.panes[self.active].go(to, select, &context);
                }
            }
            Act::Disconnect(site) => {
                let session = self.network.session(site);
                let played = session.map_or(Vec::new(), |session| {
                    let is_there = |at: &Location| Arc::ptr_eq(&at.outermost().fs, &session.fs);
                    self.playing.read_now(is_there)
                });
                match played.is_empty() {
                    true => self.disconnect(site),
                    false => self.open_dialog(Dialog::Disconnect(site, played)),
                }
            }
            Act::DisconnectNow(site) => self.disconnect(site),
            Act::Dropped(dragged, to) => match &*dragged {
                Dragged::Side(side) => {
                    self.transfer(*side, to, context.input(|input| input.modifiers.shift));
                }
                Dragged::Others(files) => self.receive(files, to),
            },
            Act::MarkPattern(pattern, set) => self.tab().mark_pattern(&pattern, set),
            Act::Start(action) => {
                self.tab().unmark_all();
                self.start(action);
            }
            Act::Pack(order) => self.pack(*order),
            Act::Created(folder, name) => {
                for (side, pane) in self.panes.iter_mut().enumerate() {
                    for tab in pane.tabs.iter_mut().filter(|tab| tab.is_about(&folder)) {
                        if side == self.active && tab.is_mixed() && !tab.is_locked {
                            // The new item may not belong into the list.
                            tab.go(folder.clone(), Some(name.clone()), &context);
                        } else if side == self.active {
                            tab.reload_at(name.clone(), &context);
                        } else {
                            tab.reload(&context);
                        }
                    }
                }
            }
            Act::Renamed(folder, moves) => {
                let folders: HashSet<_> =
                    moves.iter().filter_map(|(from, _)| from.parent()).collect();
                let folders: Vec<_> = folders
                    .into_iter()
                    .map(|path| Location::new(folder.fs.clone(), path))
                    .collect();
                for tab in self.panes.iter_mut().flat_map(|pane| &mut pane.tabs) {
                    if jobs::is_touched(&folders, tab) {
                        tab.follow(&moves, &context);
                    }
                }
            }
            Act::View(series) => match self.settings.viewer.trim() {
                "" => {
                    self.visited(series.place(), true);
                    self.pages.push(Box::new(Viewer::new(series)));
                }
                line => {
                    let program = Program::Line(line.to_owned());
                    self.open_with(series.place().clone(), program);
                }
            },
            Act::OpenWith(place, program) => self.open_with(place, program),
            Act::OpenCopy(place, program) => self.open_copy(place, program),
            Act::SystemMenu(side) => {
                let tab = self.panes[side].tab();
                let paths = tab.chosen_paths().into_iter();
                let files = paths.map(|path| tab.location.fs.native_path(&path));
                if let Some(files) = files.collect() {
                    self.menu_files = Some((self.context.cumulative_frame_nr(), files));
                    self.context.request_repaint();
                }
            }
            Act::Upload(loan, true) => self.borrowed.give_back(loan, &context),
            Act::Upload(loan, false) => self.borrowed.keep_original(loan),
            Act::Reopen(loan, place, program) => {
                match loan.and_then(|loan| self.borrowed.open(loan)) {
                    Some(copy) => self.start_with(&copy, &program),
                    None => self.fetch_and_open(place, program),
                }
            }
            Act::Seen(place) => {
                if self.pages.is_empty() {
                    self.tab().select_place(&place);
                }
            }
            Act::OpenEditor(place, _) if !self.settings.editor.trim().is_empty() => {
                let program = Program::Line(self.settings.editor.clone());
                self.open_with(place, program);
            }
            Act::OpenEditor(place, entry) => {
                self.visited(&place, true);
                let editor = Editor::new(place, entry, &context);
                self.pages.push(Box::new(editor));
            }
            Act::ShowFile(folder, name) => {
                self.close_page();
                self.panes[self.active].go(folder, Some(name), &context);
            }
            Act::ShowPlaces(base, places, marked) => {
                self.close_page();
                let source = Source::Places(Arc::new(places));
                let pane = &mut self.panes[self.active];
                pane.show(base, source, None, &context);
                pane.tab_mut().mark_when_loaded(marked);
            }
            Act::CompareFiles(files) => self.compare_files(Some(files), &context),
            Act::WithArchives(find) => {
                let act = find(&mut self.archives);
                self.act(act);
            }
            Act::ChooseForArchive(at, values) => {
                if let Some(archive) = self.archives.find(&at.fs) {
                    archive.choose(values);
                    self.reload_where(|tab| Arc::ptr_eq(&tab.location.fs, &at.fs));
                }
            }
            Act::ClosePage => self.close_page(),
            Act::Changed(place) => {
                for page in &mut self.pages {
                    page.changed(&place, &context);
                }
                if let Some(folder) = place.path.parent() {
                    let folder = Location::new(place.fs, folder);
                    self.reload_where(|tab| tab.is_about(&folder));
                }
            }
            Act::Complain(title, text) => self.toasts.bad(title, text),
            Act::Set(settings) => self.set(*settings),
            Act::SetProxyPassword(password) => self.network.set_proxy_password(password),
            Act::InstallPlugin(file) => self.network.files.install(file, &context),
            Act::AskRemovePlugin(file, title) => {
                self.open_dialog(Dialog::RemovePlugin(file, title));
            }
            Act::AskPurge(form) => self.open_dialog(Dialog::Purge(form)),
            Act::RemovePlugin(file) => self.network.files.remove(file, &context),
            Act::ChangeKeys(changes) => self.settings.keys = changes,
            Act::OpenSettings(category) => self.open_settings(category),
            Act::SetThumbnailSize(size) => self.settings.thumbnail_size = size,
            Act::ZoomTexts(zoom) => {
                let zoom = zoom.apply(zoom::TEXTS, self.settings.text_zoom);
                self.settings.text_zoom = zoom;
                zoom::set_texts(&context, zoom);
            }
            Act::QuitNow => {
                self.may_quit = true;
                context.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }

    fn tab(&mut self) -> &mut Tab {
        self.panes[self.active].tab_mut()
    }

    fn close_page(&mut self) {
        if let Some(search) = self.pages.pop().and_then(Page::keep) {
            self.search = Some(search);
        }
    }

    /// Takes over changed settings.
    fn set(&mut self, settings: Settings) {
        let old = std::mem::replace(&mut self.settings, settings);
        let new = &self.settings;
        if new.thumbnail_cache != old.thumbnail_cache {
            self.thumbnails.set_limit(new);
        }
        if new.language != old.language {
            i18n::set_language(new.language);
            self.places = ui::sidebar::places();
        }
        self.context
            .set_theme(egui::ThemePreference::from(new.theme));
        ui::dialogs::set_main_button(&self.context, new.main_button);
        self.context.set_zoom_factor(new.zoom);
        self.fonts
            .set(&self.context, [&new.interface_font, &new.text_font]);
        self.jobs.set_parallel(new.parallel_jobs);
        self.temporary.choose(new.temporary());
        self.archives.choose(new);
        self.network.proxy = new.proxy.clone();
        let off = new.plugins_off.keys().cloned().collect();
        self.network.files.set_off(off, &self.context);
        self.orders.set(new.usual_order, new.keep_orders);
        for tab in self.panes.iter_mut().flat_map(|pane| &mut pane.tabs) {
            tab.set_show_hidden(new.show_hidden);
        }
        self.follow_orders();
    }

    /// The same folder has the same order in all tabs.
    fn follow_orders(&mut self) {
        for tab in self.panes.iter_mut().flat_map(|pane| &mut pane.tabs) {
            tab.follow_orders();
        }
    }

    fn activate(&mut self, side: usize) {
        self.active = side;
    }

    fn go(&mut self, side: usize, to: Location) {
        self.panes[side].go(to, None, &self.context);
    }

    fn new_tab(&mut self, side: usize, at: Location) {
        let tab = self.panes[side].tab().beside(at, &self.context);
        self.panes[side].add(tab);
        self.activate(side);
    }

    /// Reads the active tab again. Nobody told it about changes while it was not shown.
    fn came_back(&mut self, side: usize) {
        let tab = self.panes[side].tab_mut();
        // Reading all subfolders again could take very long.
        if !tab.is_flat() {
            tab.reload(&self.context);
        }
    }

    fn close_tab(&mut self, side: usize, index: usize) {
        let pane = &mut self.panes[side];
        if pane.tabs.get(index).is_some_and(|tab| tab.is_locked) {
            let title = t().tab_is_locked.to_owned();
            self.toasts.bad(title, t().tab_is_locked_note.to_owned());
        } else {
            let shown = pane.tab().id;
            pane.close(index);
            if pane.tab().id != shown {
                self.came_back(side);
            }
        }
    }

    fn ask_tab_name(&mut self, side: usize, index: usize) {
        if let Some(tab) = self.panes[side].tabs.get(index) {
            let text = ui::pane::title(tab);
            self.open_dialog(Dialog::TabName { side, index, text });
        }
    }

    fn move_tab(&mut self, from: (usize, usize), to: (usize, usize)) {
        let (side, mut index) = to;
        let Some(tab) = self.panes[from.0].take(from.1) else {
            return;
        };
        if from.0 == side && from.1 < index {
            // It was in front of its new place itself.
            index -= 1;
        }
        self.panes[side].insert(index, tab);
        self.activate(side);
    }

    fn open_dialog(&mut self, dialog: Dialog) {
        self.last_dialog += 1;
        self.dialogs.push(Open {
            dialog,
            id: self.last_dialog,
            is_new: true,
        });
    }

    fn open_settings(&mut self, category: Category) {
        self.network.files.refused = None;
        // A plugin that shall be installed is likely under the cursor.
        let tab = self.panes[self.active].tab();
        let is_local = tab.location.fs.caps().has(Caps::LOCAL);
        let path = match &*tab.chosen_paths() {
            [path] if is_local => LocalFs::show(path),
            _ => String::new(),
        };
        let plugin = Some(path).filter(|path| path.ends_with(DLL_SUFFIX));
        self.fonts.list(&self.context);
        self.open_dialog(Dialog::Settings(SettingsPage {
            category,
            plugin: plugin.unwrap_or_default(),
            ..SettingsPage::default()
        }));
    }

    fn open_connect(&mut self, form: ConnectForm) {
        self.open_dialog(Dialog::Connect(Box::new(form)));
    }

    /// Ends a session. Nothing here may keep it alive, not even the history.
    fn disconnect(&mut self, site: u64) {
        let Some(session) = self.network.disconnect(site) else {
            return;
        };
        let is_there = |place: &Location| Arc::ptr_eq(&place.fs, &session.fs);
        for tab in self.panes.iter_mut().flat_map(|pane| &mut pane.tabs) {
            // They go on to wait, until there is another connection.
            if tab.is_from_last_time() && is_there(&tab.location.outermost()) {
                tab.wait_at(&Visit {
                    site: Some(site),
                    ..tab.visit()
                });
            }
        }
        for archive in self.archives.below(is_there) {
            self.leave(&archive);
        }
        self.leave(&session.fs);
    }

    /// Lets go of a file system for good.
    fn leave(&mut self, fs: &Arc<dyn Vfs>) {
        for tab in self.panes.iter_mut().flat_map(|pane| &mut pane.tabs) {
            tab.forget(fs, pane::local(pane::home()), &self.context);
        }
        self.clipboard.forget(fs);
        self.playing.forget(fs);
        self.search.take_if(|search| search.is_on(fs));
    }

    fn report(&mut self, result: std::io::Result<()>) {
        if let Err(error) = result {
            let title = t().error.to_owned();
            self.toasts.failed(title, &error.into());
        }
    }

    fn start_drive(&mut self, drive: &Drive, wish: Wish) {
        if wish != Wish::Open
            && let Some(path) = &drive.path
        {
            // The program itself must not be what keeps the drive busy.
            let is_there =
                |place: &Location| place.fs.caps().has(Caps::LOCAL) && place.path.starts_with(path);
            for archive in self.archives.below(is_there) {
                self.leave(&archive);
            }
            archives::let_go(is_there);
            let home = pane::local(pane::home());
            for tab in self.panes.iter_mut().flat_map(|pane| &mut pane.tabs) {
                if !tab.is_waiting() && is_there(&tab.location) {
                    tab.flee(home.clone(), &self.context);
                }
            }
            self.watcher.watch(HashSet::new());
        }
        let no_password = String::new();
        self.drives.start(drive, wish, no_password, &self.context);
    }

    /// Asks where to copy or move the chosen items of a pane.
    /// Tells it if nothing can be changed in the folder of a pane.
    fn is_fixed(&mut self, side: usize) -> bool {
        let place = self.panes[side].tab().location.clone();
        self.is_fixed_place(&place)
    }

    fn is_fixed_place(&mut self, place: &Location) -> bool {
        // Nobody knows it before the archive is open.
        let archive = self.archives.find(&place.fs);
        let is_known = archive.is_none_or(|archive| archive.is_known());
        let is_fixed = is_known && !place.fs.caps().has(Caps::WRITE);
        let file = place.file().filter(|_| is_fixed);
        let is_fixed = file.is_some();
        if let Some(file) = file {
            let name = ferro_vfs::names::display(file.path.name().unwrap_or_default());
            let title = fill(t().cannot_change, &[&name]);
            self.toasts.bad(title, t().fixed_archive.to_owned());
        }
        is_fixed
    }

    fn transfer(&mut self, side: usize, to: Location, moves: bool) {
        if moves && self.is_fixed(side) || self.is_fixed_place(&to) {
            return;
        }
        let tab = self.panes[side].tab();
        let items = tab.chosen_paths();
        if !items.is_empty() {
            let from = tab.location.clone();
            let form = TransferForm::new(moves, from, items, to, self.settings.copying());
            self.open_dialog(Dialog::Transfer(form));
        }
    }

    fn ask_how_to_pack(&mut self, side: usize) {
        let tab = self.panes[side].tab();
        let (from, items) = (tab.location.clone(), tab.chosen_paths());
        let names: Vec<_> = tab.chosen().iter().map(|item| item.name.clone()).collect();
        let kinds: Vec<_> = tab.chosen().iter().map(|item| item.kind).collect();
        let types = self.archives.creatable();
        if items.is_empty() || types.is_empty() {
            let title = match items.is_empty() {
                true => t().nothing_to_pack,
                false => t().no_archive_types,
            };
            return self.toasts.bad(title.to_owned(), String::new());
        }
        let name = match (&names[..], &kinds[..]) {
            ([name], [kind]) if !kind.is_dir_like() => {
                let stem = name.rsplit_once('.').map_or("", |(stem, _)| stem);
                // An archive in an archive needs another name.
                let is_taken = stem.is_empty() || self.archives.is_archive(name);
                if is_taken { name } else { stem }.to_owned()
            }
            ([name], _) => name.clone(),
            _ => {
                let folder = from.above().map(|(_, name)| name);
                let folder = folder.map(|name| self.archives.stem(&name).to_owned());
                folder.unwrap_or_else(|| t().archive_name.to_owned())
            }
        };
        let folder = self.place_for_new(side);
        let choices = self.settings.packing.clone();
        let form = PackForm::new(from, items, folder, &name, types, choices);
        self.open_dialog(Dialog::Pack(form));
    }

    fn pack(&mut self, mut order: Order) {
        let file_type = &order.creatable.file_type;
        let values = order.choices.values_for(file_type);
        let choices = order.choices.without_secrets(file_type);
        let create = |mode| Archives::create(&order.file, &order.creatable, values.clone(), mode);
        let to = match order.how {
            How::New => create(FileMode::Create),
            How::Replace => create(FileMode::Replace),
            How::Add => Ok(self.archives.add(order.file.clone(), values.clone())),
        };
        let to = match to {
            Ok(to) => to,
            Err(error) => {
                let name = order.file.path.name().unwrap_or_default();
                let title = fill(t().cannot_pack, &[&ferro_vfs::names::display(name)]);
                return self.toasts.failed(title, &error);
            }
        };
        self.settings.packing = choices;
        self.save_settings();
        let transfer = Transfer {
            from: order.from.fs,
            items: order.items,
            to,
            new_name: None,
            options: self.settings.copying(),
        };
        let action = match order.moves {
            true => Action::Move(transfer),
            false => Action::Copy(transfer),
        };
        self.tab().unmark_all();
        let then = match order.how {
            How::Add => Then::Nothing,
            How::New | How::Replace => Then::Packed(order.file, values),
        };
        match then {
            Then::Nothing => self.start(action),
            then => self.jobs.start(action, then, &self.context),
        }
    }

    /// Starts a job after which nothing else happens.
    fn start(&mut self, action: Action) {
        let into_archive = match &action {
            Action::Copy(Transfer { from, to, .. }) | Action::Move(Transfer { from, to, .. }) => {
                let is_elsewhere = to.file().is_some() && !Arc::ptr_eq(from, &to.fs);
                is_elsewhere.then(|| to.clone())
            }
            _ => None,
        };
        match into_archive {
            Some(to) => {
                let time = self.archives.time_to_gather(&to);
                self.jobs.add(action, &to, time, &self.context);
            }
            None => self.jobs.start(action, Then::Nothing, &self.context),
        }
    }

    /// The chosen files, of which some or all may be archives.
    fn chosen_archives(&mut self, side: usize) -> Vec<Location> {
        let tab = self.panes[side].tab();
        let chosen = tab.chosen();
        // Every part of an archive leads to the whole of it, so the first one is enough.
        let is_chosen = |name: String| {
            let mut names = chosen.iter().map(|item| &item.name);
            names.any(|chosen| chosen.eq_ignore_ascii_case(&name))
        };
        let files = chosen.iter().filter(|item| {
            let is_rest = ferro_vfs::names::first_part(&item.name).is_some_and(is_chosen);
            !item.kind.is_dir_like() && !is_rest
        });
        files.map(|item| tab.place(item)).collect()
    }

    fn has_archive(&self, files: &[Location]) -> bool {
        let mut names = files.iter().filter_map(|file| file.path.name());
        names.any(|name| self.archives.is_archive(name))
    }

    /// Reads everything in the chosen archives, or in the one that is shown.
    fn test_archives(&mut self, side: usize) {
        let mut files = self.chosen_archives(side);
        if !self.has_archive(&files)
            && let Some(shown) = self.panes[side].tab().location.file()
        {
            files = vec![shown];
        }
        if files.is_empty() {
            let title = t().nothing_to_test.to_owned();
            return self.toasts.bad(title, String::new());
        }
        let archives = files.into_iter().map(|file| self.archives.to_check(file));
        let action = Action::Check(archives.collect());
        self.jobs.start(action, Then::Nothing, &self.context);
    }

    /// Tells what has the same attributes as before in spite of a change.
    fn report_changes(
        &mut self,
        items: &[VPath],
        problems: &[ferro_core::jobs::Problem],
        count: u64,
    ) {
        if !problems.is_empty() {
            let folder = ferro_core::checksum::common_folder(items);
            let report = Report::of_changes(&folder, problems, count);
            self.open_dialog(Dialog::Report(report));
        }
    }

    fn report_check(
        &mut self,
        archives: &[Location],
        problems: &[ferro_core::jobs::Problem],
        files: u64,
    ) {
        if !problems.is_empty() {
            let report = Report::of_archives(archives, problems);
            return self.open_dialog(Dialog::Report(report));
        }
        let files_of = archives.iter().filter_map(Location::file);
        let names = files_of.map(|file| {
            let name = file.path.name().unwrap_or_default();
            ferro_vfs::names::display(name).into_owned()
        });
        let names = describe(&names.collect::<Vec<_>>());
        self.toasts.good(fill(t().intact, &[&names, &files]));
    }

    /// Unpacks the chosen archives, or what is chosen in the archive that is shown.
    fn extract(&mut self, side: usize) {
        let to = self.panes[1 - side].tab().location.clone();
        let mut files = self.chosen_archives(side);
        let tab = self.panes[side].tab();
        if let Some(shown) = tab.location.file() {
            let is_nothing_chosen = tab.chosen().is_empty();
            if !is_nothing_chosen && !self.has_archive(&files) {
                return self.transfer(side, to, false);
            }
            if is_nothing_chosen {
                files.push(shown);
            }
        }
        if files.is_empty() {
            let title = t().not_a_file.to_owned();
            return self.toasts.bad(title, String::new());
        }
        let archives = files.into_iter().map(|file| {
            let name = file.path.name().unwrap_or_default().to_owned();
            Chosen {
                folder: self.archives.stem(&name).to_owned(),
                name: ferro_vfs::names::display(&name).into_owned(),
                top: self.archives.contents(file),
            }
        });
        let form = ExtractForm::new(archives.collect(), to, self.settings.copying());
        self.open_dialog(Dialog::Extract(form));
    }

    fn remove(&mut self, permanent: bool) {
        if self.is_fixed(self.active) {
            return;
        }
        let tab = self.tab();
        let items = tab.chosen_paths();
        if !items.is_empty() {
            let form = RemoveForm::new(tab.location.clone(), items, permanent);
            self.open_dialog(Dialog::Remove(form));
        }
    }

    fn mark_and_measure(&mut self) {
        let side = self.active;
        let tab = self.tab();
        let cursor = tab.cursor();
        tab.toggle_mark(cursor);
        let folder = tab.current().filter(|item| item.kind.is_dir_like());
        if let Some(folder) = folder.filter(|item| tab.is_marked(item)).cloned() {
            self.measure(side, &folder);
        }
    }

    fn measure(&mut self, side: usize, item: &Item) {
        let tab = self.panes[side].tab();
        let context = self.context.clone();
        let measure = Measure::start(tab.place(item), move || context.request_repaint());
        let folder = tab.location.clone();
        self.measures
            .push((side, folder, item.key().into_owned(), measure));
    }

    fn open(&mut self) {
        let context = self.context.clone();
        let pane = &mut self.panes[self.active];
        if pane.tab().is_waiting() {
            return self.try_again(self.active);
        }
        let tab = pane.tab();
        let entry = match tab.row(tab.cursor()) {
            Some(Row::Parent) => return pane.go_up(&context),
            Some(Row::Entry(entry)) => entry.clone(),
            None => return,
        };
        let place = tab.place(&entry);
        if entry.kind.is_dir_like() {
            pane.go(place, None, &context);
        } else if self.archives.is_archive(&entry.name) {
            pane.go(self.archives.contents(place), None, &context);
        } else if self.settings.prefers_viewer(&entry) {
            let series = tab.series();
            self.act(Act::View(series));
        } else {
            self.open_with(place, Program::Usual);
        }
    }

    /// Starts a program with what is chosen in the panes.
    fn start_program(&mut self, line: &str) {
        let native = |place: &Location| place.fs.native_path(&place.path);
        let tab = self.panes[self.active].tab();
        let file = |item: &Item| native(&tab.place(item));
        let places = Places {
            folder: native(&tab.location),
            other: native(&self.panes[1 - self.active].tab().location),
            file: tab.current().and_then(file),
            files: tab.chosen().into_iter().filter_map(file).collect(),
        };
        self.start_words(line, toolbar::arguments(line, &places), places.folder);
    }

    /// Starts what became of a command line.
    fn start_words(
        &mut self,
        line: &str,
        words: Result<Vec<OsString>, Problem>,
        folder: Option<PathBuf>,
    ) {
        let words = match words {
            Ok(words) => words,
            Err(problem) => {
                let text = match problem {
                    Problem::Empty => t().no_program,
                    Problem::Quote => t().quote_missing,
                    Problem::NotLocal => t().only_local_files,
                };
                let title = fill(t().cannot_run, &[&line]);
                return self.toasts.bad(title, text.to_owned());
            }
        };
        if let Err(error) = system::start(&words, folder.as_deref()) {
            let title = fill(t().cannot_run, &[&words[0].to_string_lossy()]);
            self.toasts.failed(title, &error.into());
        }
    }

    /// Opens a file of any file system with another program.
    fn open_with(&mut self, place: Location, program: Program) {
        let is_played = self.settings.play_from_servers;
        self.open_outside(place, program, is_played);
    }

    /// The same, but the program gets a copy if the file is on a server.
    fn open_copy(&mut self, place: Location, program: Program) {
        self.open_outside(place, program, false);
    }

    /// `is_played` tells whether players get the address of a file on a server.
    fn open_outside(&mut self, place: Location, program: Program, is_played: bool) {
        let path = place.fs.native_path(&place.path);
        let is_folder = path.as_ref().is_some_and(|path| path.is_dir());
        self.visited(&place, !is_folder);
        if let Some(path) = path {
            return self.start_with(&path, &program);
        }
        let context = &self.context;
        let is_done = self.jobs.open_as_well(&place, &program)
            || self.borrowed.reopen(&place, &program, context)
            || is_played && {
                let tabs = self.panes.iter().flat_map(|pane| &pane.tabs);
                let folder = { tabs }.find_map(|tab| tab.folder_of(&place));
                let folder = folder.into_iter().flatten();
                (self.playing).start(&place, &program, folder, &self.programs, context)
            };
        if !is_done {
            self.fetch_and_open(place, program);
        }
    }

    /// Opens a file of this computer with another program.
    fn start_with(&mut self, path: &Path, program: &Program) {
        match program {
            Program::Usual => {
                if let Err(error) = self.programs.open(path) {
                    self.report_unopened(path, &error.into());
                }
            }
            Program::Ask => {
                let (programs, file) = (self.programs.clone(), path.to_owned());
                let window = placing::window();
                let ask = move || Ok(programs.ask(&file, window)?);
                self.choices
                    .push((path.to_owned(), Task::start(&self.context, ask)));
            }
            Program::Registered(program) => {
                if let Err(error) = self.programs.start(program, path) {
                    let title = fill(t().cannot_run, &[&program.name]);
                    self.toasts.failed(title, &error.into());
                }
            }
            Program::Line(line) => {
                let other = &self.panes[1 - self.active].tab().location;
                let folder = path.parent().map(PathBuf::from);
                let places = Places {
                    folder: folder.clone(),
                    other: other.fs.native_path(&other.path),
                    file: Some(path.to_owned()),
                    files: vec![path.to_owned()],
                };
                self.start_words(line, toolbar::with_files(line, &places), folder);
            }
        }
    }

    /// Other programs cannot read from servers, so they get a copy.
    fn fetch_and_open(&mut self, place: Location, program: Program) {
        let name = place.path.name().unwrap_or_default().to_owned();
        let folder = match Fetched::new(self.temporary.clone()) {
            Ok(folder) => Arc::new(folder),
            Err(error) => {
                let title = fill(t().cannot_open, &[&name]);
                return self.toasts.failed(title, &error);
            }
        };
        let to = Location {
            fs: folder.clone(),
            path: LocalFs::from_native(folder.path()),
        };
        let target = LocalFs::to_native(&to.path.child(&name));
        let action = Action::Copy(Transfer {
            from: place.fs.clone(),
            items: vec![place.path.clone()],
            to,
            new_name: None,
            options: CopyOptions::default(),
        });
        let looking = borrowed::look(&place, &self.context);
        let then = target.map_or(Then::Nothing, |copy| Then::Open {
            copy,
            folder,
            place,
            looking,
            programs: vec![program],
        });
        self.jobs.start(action, then, &self.context);
    }

    fn paste(&mut self) {
        if self.is_fixed(self.active) {
            return;
        }
        match self.clipboard.paste() {
            None => self
                .toasts
                .bad(t().nothing_to_paste.to_owned(), String::new()),
            Some(Paste::Files(files)) => {
                self.receive(&files, self.panes[self.active].tab().location.clone());
            }
            Some(Paste::Own { cut }) => {
                let to = self.tab().location.clone();
                let Some(clip) = self.clipboard.take() else {
                    return;
                };
                let transfer = Transfer {
                    from: clip.from,
                    items: clip.items,
                    to,
                    new_name: None,
                    options: self.settings.copying(),
                };
                let action = if cut {
                    Action::Move(transfer)
                } else {
                    Action::Copy(transfer)
                };
                self.start(action);
            }
        }
    }

    fn copy_text(&mut self, full_paths: bool) {
        let tab = self.tab();
        let texts: Vec<_> = tab
            .chosen()
            .into_iter()
            .map(|entry| {
                if full_paths {
                    format::location(&tab.place(entry))
                } else {
                    format::name(entry)
                }
            })
            .collect();
        if !texts.is_empty() {
            self.context.copy_text(texts.join("\n"));
            self.toasts.good(t().copied_names.to_owned());
        }
    }

    pub fn run(&mut self, command: Command) {
        let context = self.context.clone();
        let side = self.active;
        let other = 1 - side;
        match command {
            Command::Open => self.open(),
            Command::View | Command::Edit => {
                let tab = self.tab();
                let Some(entry) = tab.current().cloned() else {
                    return;
                };
                let place = tab.place(&entry);
                if entry.kind.is_dir_like() {
                    if command == Command::View {
                        self.measure(side, &entry);
                    }
                } else if command == Command::View {
                    self.act(Act::View(self.panes[side].tab().series()));
                } else {
                    self.act(Act::OpenEditor(place, entry.into()));
                }
            }
            Command::OpenArchive => {
                let pane = &mut self.panes[side];
                let Some(item) = pane.tab().current() else {
                    return;
                };
                let mut place = pane.tab().place(item);
                if !item.kind.is_dir_like() {
                    place = self.archives.contents(place);
                }
                pane.go(place, None, &context);
            }
            Command::Pack => self.ask_how_to_pack(side),
            Command::Extract => self.extract(side),
            Command::TestArchive => self.test_archives(side),
            Command::ListFiles => self.ask_list(side),
            Command::Checksums => self.ask_sums(side),
            Command::Verify => self.verify(side),
            Command::OpenTrash => self.pages.push(Box::new(TrashPage::new(&context))),
            Command::Split => self.ask_split(side),
            Command::CreateLink => self.ask_link(side),
            Command::Combine => self.ask_combine(side),
            Command::ArchiveOptions => {
                let at = self.tab().location.clone();
                if let Some(archive) = self.archives.with_options(&at.fs) {
                    let form = ArchiveOptions::new(at, &archive);
                    self.open_dialog(Dialog::ArchiveOptions(form));
                }
            }
            Command::OpenUsual | Command::OpenCopy => {
                let tab = self.tab();
                let known =
                    |item: &&Item| !item.kind.is_dir_like() || tab.is_known_to_others(Some(item));
                let place = tab.current().filter(known).map(|item| tab.place(item));
                match place {
                    Some(place) if command == Command::OpenCopy => {
                        self.open_copy(place, Program::Usual);
                    }
                    Some(place) => self.open_with(place, Program::Usual),
                    None => {}
                }
            }
            Command::OpenWith => {
                let tab = self.tab();
                let Some(item) = tab.current() else {
                    return;
                };
                let (place, is_folder) = (tab.place(item), item.kind.is_dir_like());
                if is_folder && !tab.is_known_to_others(Some(item)) {
                    let title = fill(t().cannot_open, &[&format::name(item)]);
                    return self.toasts.bad(title, t().unknown_to_others.to_owned());
                }
                let form = OpenWith::new(place, is_folder, self.programs.clone(), &context);
                self.open_dialog(Dialog::OpenWith(Box::new(form)));
            }
            Command::Copy | Command::Move => {
                let to = self.panes[other].tab().location.clone();
                self.transfer(side, to, command == Command::Move);
            }
            Command::Rename | Command::MultiRename | Command::NewFolder | Command::NewFile
                if self.is_fixed(side) => {}
            Command::Rename => {
                ui::files::naming::start(self.tab());
            }
            Command::MultiRename => {
                let saved = self.settings.renaming.clone();
                let last = self.settings.last_renaming.clone();
                let tab = self.tab();
                let items = tab.chosen().into_iter();
                let items: Vec<_> = items
                    .map(|item| (tab.holder(item).path, item.clone().into()))
                    .collect();
                if !items.is_empty() {
                    let page = RenamePage::new(tab.location.clone(), items, saved, last, &context);
                    self.pages.push(Box::new(page));
                }
            }
            Command::NewFolder | Command::NewFile => {
                let kind = if command == Command::NewFolder {
                    NameKind::NewFolder
                } else {
                    NameKind::NewFile
                };
                let tab = self.tab();
                // Folders are often called like something that is there, such as a file that
                // is going to be in it.
                let name = match (&kind, tab.current()) {
                    (NameKind::NewFolder, Some(item)) => item.split_name().0.to_owned(),
                    _ => String::new(),
                };
                let form = NameForm::new(kind, tab.location.clone(), name);
                self.open_dialog(Dialog::Name(form));
            }
            Command::Trash => self.remove(false),
            Command::Delete => self.remove(true),
            Command::Properties => {
                let tab = self.tab();
                let items = tab.chosen().into_iter();
                let items: Vec<_> = items
                    .map(|item| (tab.holder(item), item.clone().into()))
                    .collect();
                if !items.is_empty() {
                    let form = Properties::new(tab.location.clone(), items, &context);
                    self.open_dialog(Dialog::Properties(form));
                }
            }
            Command::ClipCopy | Command::ClipCut => {
                let tab = self.panes[side].tab();
                let items = tab.chosen_paths();
                if !items.is_empty() {
                    let from = tab.location.clone();
                    self.clipboard.set(from, items, command == Command::ClipCut);
                }
            }
            Command::ClipPaste => self.paste(),
            Command::CopyNames => self.copy_text(false),
            Command::CopyPaths => self.copy_text(true),

            Command::Mark => {
                let tab = self.tab();
                let cursor = tab.cursor();
                tab.toggle_mark(cursor);
                tab.set_cursor(cursor + 1);
            }
            Command::MarkAll => self.tab().mark_all(),
            Command::MarkFiles => self.tab().mark_files(),
            Command::UnmarkAll => self.tab().unmark_all(),
            Command::InvertMarks => self.tab().invert_marks(),
            Command::InvertFiles => self.tab().invert_marks_of_files(),
            Command::MarkAlike => self.tab().mark_alike(true),
            Command::UnmarkAlike => self.tab().mark_alike(false),
            Command::RestoreMarks => self.tab().restore_marks(),
            Command::MarkPattern | Command::UnmarkPattern => {
                self.open_dialog(Dialog::Pattern {
                    text: "*".to_owned(),
                    set: command == Command::MarkPattern,
                });
            }
            Command::Compare => {
                let [left, right] = &mut self.panes;
                let (left, right) = (left.tab_mut(), right.tab_mut());
                // In mixed lists, items are the same if their paths are.
                let entry = |item: &Item| Entry {
                    name: item.key().into_owned(),
                    ..Entry::clone(item)
                };
                let shown = |tab: &Tab| tab.shown().map(entry).collect::<Vec<_>>();
                let differences = compare(&shown(left), &shown(right));
                let counts = (differences.left.len(), differences.right.len());
                left.set_marks(differences.left);
                right.set_marks(differences.right);
                self.toasts.good(if counts == (0, 0) {
                    t().no_differences.to_owned()
                } else {
                    fill(t().differences, &[&counts.0, &counts.1])
                });
            }
            Command::CompareFiles => {
                let files = self.files_to_compare();
                self.compare_files(files, &context);
            }
            Command::Duplicates => {
                let here = self.tab().location.clone();
                let page = DuplicatesPage::new(here, self.settings.show_hidden);
                self.pages.push(Box::new(page));
            }
            Command::Sync => {
                let [left, right] =
                    [0, 1].map(|side: usize| self.panes[side].tab().location.clone());
                let hidden = self.settings.show_hidden;
                let options = self.settings.copying();
                let mut page = SyncPage::new(Pair::new(left, right), hidden, options, &context);
                page.has_sides = self.settings.sync_sides;
                self.pages.push(Box::new(page));
            }
            Command::Sizes => {
                let folders = self.tab().shown().filter(|item| item.kind.is_dir_like());
                for folder in folders.cloned().collect::<Vec<_>>() {
                    self.measure(side, &folder);
                }
            }

            Command::Parent => self.panes[side].go_up(&context),
            Command::Back => self.tab().back(&context),
            Command::Forward => self.tab().forward(&context),
            Command::Root => {
                let fs = self.tab().location.fs.clone();
                let mut root = VPath::root();
                if cfg!(windows) && fs.caps().has(Caps::LOCAL) {
                    // The top of the drive. The list of drives is above it.
                    let drive = self.tab().location.path.segments().next();
                    root = drive.map_or(root.clone(), |drive| root.child(drive));
                }
                self.go(side, Location::new(fs, root));
            }
            Command::Home => self.go(side, pane::local(pane::home())),
            Command::GoTo => {
                let text = format::location(&self.tab().location);
                self.panes[side].path_edit = Some(text);
            }
            Command::History => self.open_history(),
            Command::Refresh => {
                match self.tab().is_waiting() {
                    true => self.try_again(side),
                    false => self.tab().reload(&context),
                }
                self.drives.refresh();
                self.thumbnails.retry();
                self.icons.refresh();
            }
            Command::Filter => {
                self.filtering = Some(side);
                self.wants_filter = true;
            }
            Command::Favorite => {
                let mut here = self.tab().visit();
                here.site = here.site.or(self.network.site_of(&here.server));
                let (favorites, network) = (&mut self.settings.favorites, &self.network);
                let count = favorites.len();
                favorites.retain(|known| !known.leads_to(&here, network));
                if favorites.len() == count {
                    favorites.push(Favorite::folder(here));
                }
            }

            Command::OtherPane => self.activate(other),
            Command::Swap => self.panes.swap(0, 1),
            Command::Together => self.toggle_together(),
            Command::SameFolder => {
                let here = self.tab().location.clone();
                self.go(other, here);
            }
            Command::OpenOther => {
                let tab = self.panes[side].tab();
                let (to, select) = match tab.current() {
                    Some(item) if item.kind.is_dir_like() => (tab.place(item), None),
                    Some(item) if self.archives.is_archive(&item.name) => {
                        (self.archives.contents(tab.place(item)), None)
                    }
                    // In a mixed list, this tells where the file is.
                    Some(item) => (tab.holder(item), Some(item.name.clone())),
                    None => (tab.location.clone(), None),
                };
                self.panes[other].go(to, select, &context);
            }
            Command::NewTab => {
                let tab = self.tab().duplicate(&context);
                self.panes[side].add(tab);
            }
            Command::CloseTab => {
                let index = self.panes[side].active;
                self.close_tab(side, index);
            }
            Command::MoveTabLeft => {
                let index = self.panes[side].active;
                if index > 0 {
                    self.move_tab((side, index), (side, index - 1));
                }
            }
            Command::MoveTabRight => {
                let index = self.panes[side].active;
                self.move_tab((side, index), (side, index + 2));
            }
            Command::RenameTab => self.ask_tab_name(side, self.panes[side].active),
            Command::LockTab => {
                let tab = self.tab();
                tab.is_locked = !tab.is_locked;
            }
            Command::NextTab | Command::PreviousTab => {
                self.panes[side].cycle(command == Command::NextTab);
                self.came_back(side);
            }

            Command::Search => {
                let here = self.tab().location.clone();
                let searcher = self.archives.searcher();
                let page = match self.search.take() {
                    Some(mut page) => {
                        page.reopen(here, searcher);
                        page
                    }
                    None => {
                        let hidden = self.settings.show_hidden;
                        Box::new(SearchPage::new(here, hidden, searcher))
                    }
                };
                self.pages.push(page);
            }
            Command::Connect => {
                let Some(plugin) = self.network.plugins.first() else {
                    let title = fill(t().no_plugin, &[&"FTP"]);
                    return self.toasts.bad(title, String::new());
                };
                let site = Site::new(&plugin.manifest);
                self.open_connect(ConnectForm::new(site, Secret::new()));
            }
            Command::Terminal => {
                let location = &self.panes[side].tab().location;
                let Some(folder) = location.fs.native_path(&location.path) else {
                    return;
                };
                if !self.settings.terminal.trim().is_empty() {
                    return self.start_program(&self.settings.terminal.clone());
                }
                if let Err((program, error)) = system::open_terminal(&folder) {
                    let title = fill(t().cannot_run, &[&program]);
                    self.toasts.failed(title, &error.into());
                }
            }
            Command::UsualOrder => {
                self.tab().unsort();
                self.follow_orders();
            }
            Command::Details => self.tab().set_view(View::Details),
            Command::Brief => self.tab().set_view(View::Brief),
            Command::Thumbnails => self.tab().set_view(View::Thumbnails),
            Command::QuickView => {
                self.quick_view = match self.quick_view {
                    Some(_) => None,
                    None => Some(QuickView::default()),
                };
            }
            Command::Flat => {
                let tab = self.tab();
                if tab.is_flat() {
                    tab.go_up(&context);
                } else {
                    let here = tab.location.clone();
                    tab.show(here, Source::Below, None, &context);
                }
            }
            Command::Hidden => {
                self.settings.show_hidden ^= true;
                for tab in self.panes.iter_mut().flat_map(|pane| &mut pane.tabs) {
                    tab.set_show_hidden(self.settings.show_hidden);
                }
            }
            Command::Toolbar => self.settings.toolbar ^= true,
            Command::Sidebar => self.settings.sidebar ^= true,
            Command::Theme => {
                self.settings.theme = match context.theme() {
                    egui::Theme::Dark => Theme::Light,
                    egui::Theme::Light => Theme::Dark,
                };
                context.set_theme(egui::ThemePreference::from(self.settings.theme));
            }
            Command::Settings => self.open_settings(Category::default()),
            Command::Keys => self.open_dialog(Dialog::Keys(Box::default())),
            Command::About => self.open_dialog(Dialog::About),
            Command::Quit => context.send_viewport_cmd(ViewportCommand::Close),
        }
    }

    // The end

    /// A window that nobody sees might not be drawn, but can still be closed.
    pub fn before_frame(&mut self) {
        if self.is_unseen() {
            self.close_request();
        }
    }

    /// Whether the window is minimized or behind others.
    fn is_unseen(&self) -> bool {
        self.context
            .input(|input| input.viewport().visible() == Some(false))
    }

    /// Holds back the end of the program while files are being processed.
    fn close_request(&mut self) {
        let is_closing = self
            .context
            .input(|input| input.viewport().close_requested());
        if !is_closing {
            return;
        }
        if self.may_quit {
            return;
        }
        if let Some(page) = self.pages.last_mut().filter(|page| page.has_changes()) {
            page.want_to_leave(&mut Vec::new());
            self.stay();
            return;
        }
        let is_upload = |open: &Open| matches!(open.dialog, Dialog::Upload(..));
        if self.ask_for_uploads() || self.dialogs.iter().any(is_upload) {
            // The copies are deleted at the end.
            self.stay();
            return;
        }
        let is_working = self.pages.iter().any(|page| page.is_working());
        let is_busy = self.jobs.is_busy() || is_working || !self.borrowed.is_idle();
        let played = self.playing.read_now(|_| true);
        if !is_busy && played.is_empty() {
            return;
        }
        self.stay();
        let is_asked = |open: &Open| matches!(open.dialog, Dialog::Quit(..));
        if !self.dialogs.iter().any(is_asked) {
            self.open_dialog(Dialog::Quit(is_busy, played));
        }
    }

    /// Does not let the window close. The user has to see why.
    fn stay(&self) {
        self.context.send_viewport_cmd(ViewportCommand::CancelClose);
        if self.is_unseen() {
            for wish in [ViewportCommand::Minimized(false), ViewportCommand::Focus] {
                self.context.send_viewport_cmd(wish);
            }
        }
    }

    fn remember_window(&mut self) {
        let window = &mut self.settings.window;
        self.follower.end(&self.context, window);
        window.active_pane = self.active;
        let site = |server: &str| self.network.site_of(server);
        window.panes = [self.panes[0].saved(site), self.panes[1].saved(site)];
        self.settings.window = self.settings.last_window();
    }

    fn save_settings(&mut self) {
        self.save_history();
        if self.settings == self.saved {
            return;
        }
        // Moving the line between the panes changes something in every frame.
        if self.context.input(|input| input.pointer.any_down()) {
            return;
        }
        self.saved = self.settings.clone();
        let Err(error) = self.storage.save(SETTINGS, &self.settings) else {
            return;
        };
        log::warn!("cannot save the settings: {error}");
        // On a disk that is only for reading, every change would say it again.
        if !std::mem::replace(&mut self.has_told_of_settings, true) {
            let folder = self.storage.folder().unwrap_or(Path::new(""));
            let text = fill(t().settings_problem, &[&folder.display()]);
            let error = format::error(&error.into());
            self.toasts.bad(text, error);
        }
    }

    /// For tests: whether everything that was started has ended.
    pub fn is_idle(&self) -> bool {
        // Everything waits for the answer.
        let is_question = |open: &Open| matches!(open.dialog, Dialog::Question(_));
        if self.dialogs.last().is_some_and(is_question) {
            return true;
        }
        let is_naming = |tab: &Tab| tab.naming.as_ref().is_some_and(Naming::is_busy);
        let is_loading = |tab: &Tab| tab.is_loading() || is_naming(tab);
        !self.jobs.is_busy()
            && !self
                .panes
                .iter()
                .any(|pane| pane.tabs.iter().any(is_loading))
            && self.unfinished.is_none()
            && self.measures.is_empty()
            && self.borrowed.is_idle()
            && self.playing.is_idle()
            && self.new_buttons.is_empty()
            && self.dialogs.iter().all(Open::is_idle)
            && self.network.is_idle()
            && self.fonts.is_idle()
            && self.thumbnails.is_idle()
            && self.icons.is_idle()
            && self.pages.iter().all(|page| page.is_idle())
            && !self.quick_view.as_ref().is_some_and(QuickView::is_busy)
    }
}

/// Understands a place that the user typed. Relative ones start at `base`.
pub fn parse_location(text: &str, base: &Location) -> Location {
    if let Some(file) = base.file() {
        // An archive is written like a folder.
        let inside = base.path.relative_to(&VPath::root()).unwrap_or_default();
        let here = Location::new(file.fs.clone(), file.path.resolve(inside));
        let to = parse_location(text, &here);
        let is_same_fs = to == Location::new(file.fs.clone(), to.path.clone());
        return match to.path.relative_to(&file.path) {
            Some(path) if is_same_fs => Location::new(base.fs.clone(), VPath::new(path)),
            _ => to,
        };
    }
    let text = text.trim();
    let (text, is_file) = match text.strip_prefix("file://") {
        Some(rest) => (rest, true),
        None => (text, false),
    };
    if base.fs.caps().has(Caps::LOCAL) {
        return Location::new(base.fs.clone(), LocalFs::parse(text, &base.path));
    }
    // Without these, there would be no way back from a server.
    let is_drive = cfg!(windows) && text.as_bytes().get(1) == Some(&b':');
    if is_file || is_drive || text == "~" || text.starts_with("~/") {
        return pane::local(LocalFs::parse(text, &VPath::root()));
    }
    let label = base.fs.label();
    let path = match text.strip_prefix(&label) {
        Some(rest) => VPath::new(rest),
        None => base.path.resolve(text),
    };
    Location::new(base.fs.clone(), path)
}
