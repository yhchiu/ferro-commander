//! The window with the settings. They take effect right away.

use super::{
    complaint,
    dialogs::{Choice, field, field_with_hint, password_field, plain_buttons, window},
    dropdown,
    files::column_title,
    font_list, icon_button, line, note,
    temporary::{self, Look},
    toolbar_editor,
    zoom::{self, INTERFACE},
};
use crate::{
    app::Act,
    fonts::{Fonts, Purpose},
    format,
    i18n::{Language, fill, t},
    network::Network,
    orders::{COLUMNS, Orders},
    plugins::{Found, State},
    settings::{FileIcons, MainButton, ProxyKind, Settings, Theme, ThumbnailSize},
    theme::{self, palette},
    viewable::EXCEPTIONS,
};
use egui::{
    Align, Context, CornerRadius, DragValue, EventFilter, FontId, Id, Key, Label, Layout, Rect,
    RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, WidgetType,
    pos2, vec2,
};
use egui_phosphor::regular as icon;
use ferro_plugin::Text;
use ferro_temporary::Store;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

/// What is needed to draw the dialog.
#[derive(Clone, Copy)]
pub struct Sources<'a> {
    pub settings: &'a Settings,
    pub orders: &'a Orders,
    pub network: &'a Network,
    pub fonts: &'a Fonts,
    /// The folder of the active pane, if it is on this computer.
    pub here: Option<&'a str>,
    /// Whether the system has icons for files.
    pub has_icons: bool,
    /// Whether the system has something to say about files.
    pub has_remarks: bool,
    /// The folder with the settings.
    pub kept_in: Option<&'a Path>,
    pub temporary: &'a Arc<Store>,
}

/// Settings that are shown together.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Category {
    #[default]
    Appearance,
    List,
    Toolbar,
    Operations,
    Temporary,
    Programs,
    Network,
    Plugins,
}

impl Category {
    const ALL: [Self; 8] = [
        Self::Appearance,
        Self::List,
        Self::Toolbar,
        Self::Operations,
        Self::Temporary,
        Self::Programs,
        Self::Network,
        Self::Plugins,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Appearance => t().appearance,
            Self::List => t().file_list,
            Self::Toolbar => t().cmd_toolbar,
            Self::Operations => t().file_operations,
            Self::Temporary => t().temporary_files,
            Self::Programs => t().external_programs,
            Self::Network => t().network,
            Self::Plugins => t().plugins,
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Appearance => icon::PALETTE,
            Self::List => icon::LIST_BULLETS,
            Self::Toolbar => icon::SQUARE_SPLIT_VERTICAL,
            Self::Operations => icon::COPY,
            Self::Temporary => icon::HOURGLASS,
            Self::Programs => icon::TERMINAL_WINDOW,
            Self::Network => icon::GLOBE,
            Self::Plugins => icon::PLUGS,
        }
    }
}

/// The state of the dialog.
#[derive(Default)]
pub struct SettingsPage {
    pub category: Category,
    /// The file of a plugin to install.
    pub plugin: String,
    pub temporary: Look,
}

const WIDTH: f32 = 720.0;
const HEIGHT: f32 = 400.0;
/// Width of the categories next to the settings.
const SIDE: f32 = 176.0;
/// Dialogs that are narrower have a list to choose from above the settings.
const NARROW: f32 = 500.0;
/// Fields do not get wider than this.
pub const FIELD: f32 = 300.0;

/// Returns whether the dialog stays. `is_new` gives the keyboard to the categories.
pub fn show(
    context: &Context,
    id: Id,
    page: &mut SettingsPage,
    is_new: bool,
    sources: Sources,
    acts: &mut Vec<Act>,
) -> bool {
    let mut settings = sources.settings.clone();
    let choice = window(context, id, WIDTH, t().cmd_settings, |ui| {
        // The same for all categories, so that the dialog does not jump.
        let height = (ui.ctx().content_rect().height() - 170.0).clamp(60.0, HEIGHT);
        if ui.available_width() < NARROW {
            let options = Category::ALL.map(|category| (category, category.title()));
            let category = &mut page.category;
            dropdown(ui, id.with("category"), t().category, category, options);
            let area = place(ui, height - 60.0);
            let mut ui = ui.new_child(UiBuilder::new().max_rect(area));
            content(&mut ui, id, page, &mut settings, sources, acts);
        } else {
            let area = place(ui, height);
            let (side, rest) = area.split_left_right_at_x(area.left() + SIDE);
            let mut left = ui.new_child(UiBuilder::new().max_rect(side));
            categories(&mut left, id, &mut page.category, is_new);
            let edge = Stroke::new(1.0_f32, palette(ui).border);
            ui.painter().vline(rest.left() + 12.0, area.y_range(), edge);
            let rest = rest.with_min_x(rest.left() + 32.0);
            let mut right = ui.new_child(UiBuilder::new().max_rect(rest));
            content(&mut right, id, page, &mut settings, sources, acts);
        }
        let close = plain_buttons(ui, |ui| ui.button(t().close).clicked());
        close.then_some(Choice::Leave)
    });
    if settings != *sources.settings {
        acts.push(Act::Set(Box::new(settings)));
    }
    choice.is_none()
}

fn place(ui: &mut Ui, height: f32) -> Rect {
    let size = vec2(ui.available_width(), height);
    ui.allocate_exact_size(size, Sense::hover()).0
}

/// The categories one below the other. Only the chosen one can have the
/// keyboard, so that Tab leads to its settings.
fn categories(ui: &mut Ui, id: Id, chosen: &mut Category, is_new: bool) {
    let p = palette(ui);
    let key_id = |category: Category| id.with(("category", category as usize));
    let before = *chosen;
    if ui.memory(|memory| memory.has_focus(key_id(before))) {
        let filter = EventFilter {
            vertical_arrows: true,
            ..Default::default()
        };
        ui.memory_mut(|memory| memory.set_focus_lock_filter(key_id(before), filter));
        let index = before as usize;
        let last = Category::ALL.len() - 1;
        let to = ui.input(|input| {
            let keys = [
                (Key::ArrowUp, index.saturating_sub(1)),
                (Key::ArrowDown, (index + 1).min(last)),
                (Key::Home, 0),
                (Key::End, last),
            ];
            keys.into_iter().find(|(key, _)| input.key_pressed(*key))
        });
        if let Some((_, to)) = to {
            *chosen = Category::ALL[to];
        }
    }

    ui.spacing_mut().item_spacing.y = 2.0;
    for category in Category::ALL {
        let size = vec2(ui.available_width(), 32.0);
        let (_, area) = ui.allocate_space(size);
        let is_chosen = category == *chosen;
        let sense = if is_chosen {
            Sense::click()
        } else {
            Sense::CLICK
        };
        let response = ui.interact(area, key_id(category), sense);
        let title = category.title();
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::SelectableLabel, true, is_chosen, title)
        });
        let radius = CornerRadius::same(theme::RADIUS);
        if is_chosen {
            ui.painter().rect_filled(area, radius, p.accent_fill());
        } else if response.hovered() {
            ui.painter().rect_filled(area, radius, p.hover);
        }
        if response.has_focus() {
            let stroke = Stroke::new(1.0_f32, p.accent);
            ui.painter()
                .rect_stroke(area, radius, stroke, StrokeKind::Inside);
        }
        let (symbol, text) = if is_chosen {
            (p.accent_text, p.accent_text)
        } else {
            (p.dim, p.text)
        };
        let inner = area.shrink2(vec2(10.0, 0.0));
        let glyph = Rect::from_min_size(inner.min, vec2(18.0, inner.height()));
        let font = FontId::proportional(17.0);
        line(ui, glyph, category.icon(), font, symbol, Align::Center);
        let rest = Rect::from_min_max(pos2(glyph.right() + 9.0, inner.top()), inner.max);
        line(ui, rest, title, theme::medium(13.5), text, Align::Min);
        if response.clicked() {
            *chosen = category;
        }
    }
    if is_new || *chosen != before {
        ui.memory_mut(|memory| memory.request_focus(key_id(*chosen)));
    }
}

fn content(
    ui: &mut Ui,
    id: Id,
    page: &mut SettingsPage,
    settings: &mut Settings,
    sources: Sources,
    acts: &mut Vec<Act>,
) {
    let category = page.category;
    // Has a list that scrolls below its buttons.
    if category == Category::Toolbar {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 12.0);
        return toolbar_editor::show(ui, id, settings, sources.here);
    }
    ScrollArea::vertical()
        .id_salt(category as usize)
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 12.0);
            match category {
                Category::Appearance => appearance(ui, id, settings, sources),
                Category::List => list(ui, id, settings, sources, acts),
                Category::Toolbar => {}
                Category::Operations => operations(ui, id, settings),
                Category::Temporary => {
                    temporary::show(ui, id, &mut page.temporary, settings, sources.temporary);
                }
                Category::Programs => programs(ui, id, settings),
                Category::Network => connections(ui, id, settings, sources.network, acts),
                Category::Plugins => plugins(ui, id, &mut page.plugin, settings, sources, acts),
            }
        });
}

/// Draws fields that would look odd as wide as the dialog.
fn fields(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    ui.scope(|ui| {
        ui.set_max_width(ui.available_width().min(FIELD));
        content(ui);
    });
}

fn appearance(ui: &mut Ui, id: Id, settings: &mut Settings, sources: Sources) {
    fields(ui, |ui| {
        let languages = [
            (Language::Auto, t().like_system),
            (Language::English, "English"),
            (Language::TraditionalChinese, "繁體中文"),
        ];
        let language = &mut settings.language;
        dropdown(ui, id.with("language"), t().language, language, languages);
        let themes = [
            (Theme::System, t().like_system),
            (Theme::Light, t().light),
            (Theme::Dark, t().dark),
        ];
        dropdown(ui, id.with("theme"), t().theme, &mut settings.theme, themes);
        if sources.has_icons {
            let icons = [
                (FileIcons::Own, t().icons_own),
                (FileIcons::System, t().icons_system),
            ];
            let chosen = &mut settings.file_icons;
            dropdown(ui, id.with("icons"), t().file_icons, chosen, icons);
        }
        let mut percent = zoom::percent(settings.zoom);
        let before = percent;
        let names: Vec<_> = INTERFACE.iter().map(|step| format!("{step} %")).collect();
        let options = INTERFACE
            .iter()
            .copied()
            .zip(names.iter().map(String::as_str));
        dropdown(ui, id.with("zoom"), t().zoom, &mut percent, options);
        if percent != before {
            settings.zoom = percent as f32 / 100.0;
        }
        let (purpose, choice) = (Purpose::Interface, &mut settings.interface_font);
        let (id_of_list, label) = (id.with("interface-font"), t().interface_font);
        font_list::show(
            ui,
            id_of_list,
            label,
            "Inter",
            purpose,
            choice,
            sources.fonts,
        );
        let (purpose, choice) = (Purpose::Texts, &mut settings.text_font);
        let (id_of_list, label) = (id.with("text-font"), t().text_font);
        font_list::show(
            ui,
            id_of_list,
            label,
            "Hack",
            purpose,
            choice,
            sources.fonts,
        );
        let places = [
            (MainButton::Right, t().main_button_right),
            (MainButton::Left, t().main_button_left),
        ];
        let place = &mut settings.main_button;
        dropdown(ui, id.with("main-button"), t().main_button, place, places);
    });
    ui.checkbox(&mut settings.keep_window, t().keep_window);
    note(ui, t().keep_window_note);
    ui.separator();
    ui.checkbox(&mut settings.sidebar, t().cmd_sidebar);
    ui.checkbox(&mut settings.function_keys, t().show_function_keys);
    if let Some(folder) = sources.kept_in {
        note(ui, fill(t().settings_folder, &[&folder.display()]));
    }
}

fn list(ui: &mut Ui, id: Id, settings: &mut Settings, sources: Sources, acts: &mut Vec<Act>) {
    ui.checkbox(&mut settings.show_hidden, t().cmd_hidden);
    ui.checkbox(&mut settings.compact, t().compact);
    ui.checkbox(&mut settings.file_hints, t().file_hints);
    if sources.has_remarks {
        let has_hints = settings.file_hints;
        let system = &mut settings.system_hints;
        ui.add_enabled_ui(has_hints, |ui| ui.checkbox(system, t().system_hints));
    }
    ui.checkbox(&mut settings.rename_with_click, t().rename_with_click);
    ui.separator();
    fields(ui, |ui| {
        let columns = COLUMNS.map(|(column, _)| (column, column_title(column)));
        let column = &mut settings.usual_order.column;
        dropdown(ui, id.with("order"), t().usual_order, column, columns);
    });
    ui.checkbox(&mut settings.usual_order.descending, t().descending);
    ui.checkbox(&mut settings.keep_orders, t().keep_orders);
    note(ui, t().keep_orders_note);
    let count = sources.orders.count();
    let label = fill(t().forget_orders, &[&count]);
    let forget = ui.add_enabled_ui(count > 0, |ui| ui.button(label));
    if forget.inner.clicked() {
        acts.push(Act::ForgetOrders);
    }
    ui.separator();
    fields(ui, |ui| {
        let sizes = ThumbnailSize::ALL.map(|size| (size, size_title(size)));
        let size = &mut settings.thumbnail_size;
        dropdown(ui, id.with("thumbnails"), t().thumbnail_size, size, sizes);
    });
    ui.horizontal_wrapped(|ui| {
        let label = ui.label(t().thumbnail_cache);
        let limit = DragValue::new(&mut settings.thumbnail_cache)
            .range(0..=100_000)
            .suffix(" MB");
        super::fields::number(ui, limit).labelled_by(label.id);
    });
    ui.checkbox(&mut settings.server_thumbnails, t().server_thumbnails);
    note(ui, t().server_thumbnails_note);
}

pub fn size_title(size: ThumbnailSize) -> &'static str {
    match size {
        ThumbnailSize::Small => t().size_small,
        ThumbnailSize::Medium => t().size_medium,
        ThumbnailSize::Large => t().size_large,
        ThumbnailSize::Huge => t().size_huge,
    }
}

fn operations(ui: &mut Ui, id: Id, settings: &mut Settings) {
    fields(ui, |ui| {
        let numbers = [(1, "1"), (2, "2"), (3, "3"), (4, "4"), (8, "8")];
        let jobs = &mut settings.parallel_jobs;
        dropdown(ui, id.with("jobs"), t().parallel_jobs, jobs, numbers);
    });
    ui.horizontal_wrapped(|ui| {
        let ask = ui.checkbox(&mut settings.ask_for_large_files, t().ask_for_large_files);
        let limit = DragValue::new(&mut settings.large_file)
            .range(0..=100_000_000)
            .suffix(" MB");
        let number = |ui: &mut Ui| super::fields::number(ui, limit);
        ui.add_enabled(settings.ask_for_large_files, number)
            .labelled_by(ask.id);
    });
    note(ui, t().safely_note);
    note(ui, t().directly_note);
    ui.add_space(6.0);
    ui.checkbox(&mut settings.verify_copies, t().verify_copies);
    note(ui, t().verify_note);
}

fn programs(ui: &mut Ui, id: Id, settings: &mut Settings) {
    ui.checkbox(&mut settings.open_in_viewer, t().open_in_viewer);
    note(ui, t().open_in_viewer_note);
    ui.add_enabled_ui(settings.open_in_viewer, |ui| {
        let exceptions = &mut settings.viewer_exceptions;
        fields(ui, |ui| {
            field(
                ui,
                id.with("exceptions"),
                t().viewer_exceptions,
                exceptions,
                false,
                None,
            );
        });
        if exceptions != EXCEPTIONS && ui.button(t().usual_values).clicked() {
            EXCEPTIONS.clone_into(exceptions);
        }
    });
    ui.separator();
    fields(ui, |ui| {
        let programs = [
            (t().viewer_program, &mut settings.viewer),
            (t().editor_program, &mut settings.editor),
            (t().compare_program, &mut settings.comparer),
            (t().terminal_program, &mut settings.terminal),
        ];
        for (label, line) in programs {
            field(ui, id.with(label), label, line, false, None);
        }
    });
    note(ui, t().programs_note);
    note(ui, t().program_file_note);
}

fn connections(
    ui: &mut Ui,
    id: Id,
    settings: &mut Settings,
    network: &Network,
    acts: &mut Vec<Act>,
) {
    let proxy = &mut settings.proxy;
    fields(ui, |ui| {
        let kinds = [
            (ProxyKind::None, t().no_proxy),
            (ProxyKind::Http, "HTTP"),
            (ProxyKind::Socks5, "SOCKS5"),
        ];
        dropdown(ui, id.with("proxy"), t().proxy, &mut proxy.kind, kinds);
        if proxy.kind == ProxyKind::None {
            return;
        }
        let key = |name| id.with(("proxy", name));
        field(ui, key("host"), t().address, &mut proxy.host, false, None);
        let mut port = proxy.port.map_or(String::new(), |port| port.to_string());
        let usual = proxy.usual_port().to_string();
        field_with_hint(ui, key("port"), t().port, &mut port, &usual);
        port.retain(|character| character.is_ascii_digit());
        // What is too large does not get in.
        proxy.port = port
            .parse()
            .ok()
            .or(proxy.port.filter(|_| !port.is_empty()));
        field(ui, key("user"), t().user, &mut proxy.user, false, None);
        let typed = network.proxy_password.as_ref();
        let hint = match typed {
            None if proxy.has_password => t().kept_password,
            _ => "",
        };
        let mut password = typed.cloned().unwrap_or_default();
        let id = key("password");
        password_field(ui, id, t().password, &mut password, hint, false);
        if password != typed.map_or("", String::as_str) {
            proxy.has_password = !password.is_empty();
            acts.push(Act::SetProxyPassword(password));
        }
    });
    let manifests = network.plugins.iter().map(|plugin| &plugin.manifest);
    let names = manifests
        .filter(|manifest| manifest.uses_proxy)
        .map(|manifest| manifest.name.get(t().code));
    let names: Vec<_> = names.collect();
    if !names.is_empty() {
        note(ui, fill(t().proxy_note, &[&names.join(", ")]));
    }
    if proxy.kind != ProxyKind::None {
        note(ui, t().proxy_password_note);
    }
    ui.separator();
    ui.checkbox(&mut settings.play_from_servers, t().play_from_servers);
    note(ui, t().play_from_servers_note);
    note(ui, t().play_from_servers_programs);
}

fn plugins(
    ui: &mut Ui,
    id: Id,
    path: &mut String,
    settings: &mut Settings,
    sources: Sources,
    acts: &mut Vec<Act>,
) {
    let files = &sources.network.files;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        for file in &files.found {
            plugin(ui, file, files.is_busy(), &mut settings.plugins_off, acts);
        }
    });
    if files.found.is_empty() && !files.is_busy() {
        note(ui, t().no_plugins);
    }
    let Some(folder) = files.own_folder() else {
        return;
    };
    ui.separator();
    let mut submitted = false;
    ui.add_enabled_ui(!files.is_busy(), |ui| {
        ui.horizontal_top(|ui| {
            let button = 110.0;
            let width = ui.available_width() - button;
            ui.allocate_ui(vec2(width, 48.0), |ui| {
                let id = id.with("plugin");
                ui.vertical(|ui| {
                    submitted |= field(ui, id, t().plugin_file, path, false, None);
                });
            });
            ui.vertical(|ui| {
                // As high as the title of the field.
                ui.add_space(19.0);
                submitted |= ui.button(t().install).clicked();
            });
        });
    });
    if files.is_installing() {
        ui.spinner();
    } else if let Some((path, error)) = &files.refused {
        let name = path.file_name().unwrap_or(path.as_os_str());
        let name = name.to_string_lossy();
        complaint(ui, &format!("{name}: {}", format::load_error(error)));
    }
    // Paths are often copied together with the quotation marks around them.
    let file = path.trim().trim_matches('"');
    if submitted && !file.is_empty() {
        let here = sources.here.map(PathBuf::from).unwrap_or_default();
        acts.push(Act::InstallPlugin(here.join(file)));
    }
    note(ui, t().plugins_note);
    note(ui, fill(t().plugin_folder, &[&folder.display()]));
}

/// One line of the list, with everything that can be done with the plugin.
fn plugin(
    ui: &mut Ui,
    file: &Found,
    is_busy: bool,
    off: &mut BTreeMap<String, Text>,
    acts: &mut Vec<Act>,
) {
    let kept = off
        .get(&file.name)
        .map(|name| name.get(t().code).to_owned());
    let (name, about) = match &file.state {
        State::Loaded(plugin) => {
            let manifest = &plugin.manifest;
            let endings = manifest
                .files
                .iter()
                .filter_map(|file| file.endings.first());
            let subjects: Vec<_> = manifest.schemes.iter().chain(endings).cloned().collect();
            let about = format!("{} · {}", manifest.version, subjects.join(", "));
            (manifest.name.get(t().code).to_owned(), about)
        }
        State::Off => (kept.unwrap_or(file.name.clone()), String::new()),
        State::Failed(_) => {
            let name = file.path.file_name().unwrap_or_default();
            (name.to_string_lossy().into_owned(), String::new())
        }
    };
    let row = ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        match &file.state {
            State::Failed(error) => {
                let text = format!("{name}: {}", format::load_error(error));
                let room = vec2(ui.available_width() - 40.0, 0.0);
                let layout = Layout::top_down(Align::Min);
                ui.allocate_ui_with_layout(room, layout, |ui| complaint(ui, &text));
            }
            state => {
                let mut is_on = !off.contains_key(&file.name);
                let was_on = is_on;
                ui.checkbox(&mut is_on, &name);
                let button = if file.is_own { 40.0 } else { 0.0 };
                ui.scope(|ui| {
                    ui.set_max_width(ui.available_width() - button);
                    let about = RichText::new(about).size(12.5).color(palette(ui).dim);
                    ui.add(Label::new(about).truncate());
                });
                match state {
                    State::Loaded(plugin) if was_on && !is_on => {
                        off.insert(file.name.clone(), plugin.manifest.name.clone());
                    }
                    _ if is_on && !was_on => {
                        off.remove(&file.name);
                    }
                    _ => {}
                }
            }
        }
        if file.is_own {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = fill(t().remove_plugin, &[&name]);
                ui.add_enabled_ui(!is_busy, |ui| {
                    if icon_button(ui, icon::TRASH, &label, 28.0).clicked() {
                        acts.push(Act::AskRemovePlugin(file.path.clone(), name.clone()));
                    }
                });
            });
        }
    });
    row.response.on_hover_text(file.path.display().to_string());
}
