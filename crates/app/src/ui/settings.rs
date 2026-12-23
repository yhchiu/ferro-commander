//! The window with the settings. They take effect right away.

use super::{
    dialogs::{Choice, buttons, field, field_with, window},
    dropdown, line, note, toolbar_editor,
};
use crate::{
    app::Act,
    format,
    i18n::{Language, fill, t},
    network::Network,
    settings::{ProxyKind, Settings, Theme, ThumbnailSize},
    theme::{self, palette},
};
use egui::{
    Align, Context, CornerRadius, DragValue, EventFilter, FontId, Id, Key, Rect, RichText,
    ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, WidgetType, pos2, vec2,
};
use egui_phosphor::regular as icon;

/// What is needed to draw the dialog.
#[derive(Clone, Copy)]
pub struct Sources<'a> {
    pub settings: &'a Settings,
    pub network: &'a Network,
    /// The folder of the active pane, if it is on this computer.
    pub here: Option<&'a str>,
}

/// Settings that are shown together.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Category {
    #[default]
    Appearance,
    List,
    Toolbar,
    Operations,
    Programs,
    Network,
    Plugins,
}

impl Category {
    const ALL: [Self; 7] = [
        Self::Appearance,
        Self::List,
        Self::Toolbar,
        Self::Operations,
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
            Self::Programs => icon::TERMINAL_WINDOW,
            Self::Network => icon::GLOBE,
            Self::Plugins => icon::PLUGS,
        }
    }
}

const WIDTH: f32 = 720.0;
const HEIGHT: f32 = 400.0;
/// Width of the categories next to the settings.
const SIDE: f32 = 176.0;
/// Dialogs that are narrower have a list to choose from above the settings.
const NARROW: f32 = 500.0;
/// Fields do not get wider than this.
const FIELD: f32 = 300.0;

/// Returns whether the dialog stays. `is_new` gives the keyboard to the categories.
pub fn show(
    context: &Context,
    id: Id,
    category: &mut Category,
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
            dropdown(ui, id.with("category"), t().category, category, options);
            let area = place(ui, height - 60.0);
            let mut ui = ui.new_child(UiBuilder::new().max_rect(area));
            content(&mut ui, id, *category, &mut settings, sources, acts);
        } else {
            let area = place(ui, height);
            let (side, rest) = area.split_left_right_at_x(area.left() + SIDE);
            let mut left = ui.new_child(UiBuilder::new().max_rect(side));
            categories(&mut left, id, category, is_new);
            let edge = Stroke::new(1.0_f32, palette(ui).border);
            ui.painter().vline(rest.left() + 12.0, area.y_range(), edge);
            let rest = rest.with_min_x(rest.left() + 32.0);
            let mut right = ui.new_child(UiBuilder::new().max_rect(rest));
            content(&mut right, id, *category, &mut settings, sources, acts);
        }
        let close = buttons(ui, |ui| ui.button(t().close).clicked());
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
    category: Category,
    settings: &mut Settings,
    sources: Sources,
    acts: &mut Vec<Act>,
) {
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
                Category::Appearance => appearance(ui, id, settings),
                Category::List => list(ui, id, settings),
                Category::Toolbar => {}
                Category::Operations => operations(ui, id, settings),
                Category::Programs => programs(ui, id, settings),
                Category::Network => connections(ui, id, settings, sources.network, acts),
                Category::Plugins => plugins(ui, sources.network),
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

fn appearance(ui: &mut Ui, id: Id, settings: &mut Settings) {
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
        let mut percent = (settings.zoom * 100.0).round() as u32;
        let before = percent;
        let names = ["75 %", "90 %", "100 %", "110 %", "125 %", "150 %", "200 %"];
        let options = [75, 90, 100, 110, 125, 150, 200].into_iter().zip(names);
        dropdown(ui, id.with("zoom"), t().zoom, &mut percent, options);
        if percent != before {
            settings.zoom = percent as f32 / 100.0;
        }
    });
    ui.checkbox(&mut settings.sidebar, t().cmd_sidebar);
    ui.checkbox(&mut settings.function_keys, t().show_function_keys);
}

fn list(ui: &mut Ui, id: Id, settings: &mut Settings) {
    ui.checkbox(&mut settings.show_hidden, t().cmd_hidden);
    ui.checkbox(&mut settings.compact, t().compact);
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
        ui.add(limit).labelled_by(label.id);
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
        ui.add_enabled(settings.ask_for_large_files, limit)
            .labelled_by(ask.id);
    });
    note(ui, t().safely_note);
    note(ui, t().directly_note);
    ui.add_space(6.0);
    ui.checkbox(&mut settings.verify_copies, t().verify_copies);
    note(ui, t().verify_note);
}

fn programs(ui: &mut Ui, id: Id, settings: &mut Settings) {
    fields(ui, |ui| {
        let programs = [
            (t().viewer_program, &mut settings.viewer),
            (t().editor_program, &mut settings.editor),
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
        field_with(ui, key("port"), t().port, &mut port, false, None, |edit| {
            edit.hint_text(usual)
        });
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
        field_with(ui, id, t().password, &mut password, false, None, |edit| {
            edit.password(true).hint_text(hint)
        });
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
}

fn plugins(ui: &mut Ui, network: &Network) {
    ui.spacing_mut().item_spacing.y = 4.0;
    for plugin in &network.plugins {
        let manifest = &plugin.manifest;
        ui.horizontal(|ui| {
            let color = palette(ui).success;
            ui.label(RichText::new(icon::CHECK_CIRCLE).size(16.0).color(color));
            ui.label(manifest.name.get(t().code));
            note(
                ui,
                format!("{} · {}", manifest.version, manifest.schemes.join(", ")),
            );
        })
        .response
        .on_hover_text(plugin.path.display().to_string());
    }
    for (path, error) in &network.failed {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        super::complaint(ui, &format!("{name}: {}", format::error(error)));
    }
    if network.plugins.is_empty() && network.failed.is_empty() {
        note(ui, t().no_plugins);
    }
    if let Some(folder) = &network.plugin_folder {
        note(ui, format!("{} {}", t().plugin_folder, folder.display()));
    }
}
