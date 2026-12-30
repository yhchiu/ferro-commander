//! A pane: tabs, path, files and what there is to say about them.

use super::{fields, files, icon_button, line, text_width};
use crate::{
    app::{Act, Shared},
    dragging::Dragged,
    format,
    i18n::{fill, t},
    keys::Command,
    pane::Pane,
    settings::{ThumbnailSize, View},
    source::Source,
    tab::Tab,
    theme::{self, palette},
    thumbnails::Thumbnails,
};
use egui::{
    Align, CornerRadius, FontId, Frame, Id, Key, Layout, Margin, Popup, Rect, Sense,
    SetOpenCommand, Stroke, StrokeKind, TextEdit, Ui, UiBuilder, Vec2, WidgetInfo, WidgetType,
    vec2,
};
use egui_phosphor::regular as icon;
use ferro_core::Location;
use ferro_vfs::{Caps, VPath};
use std::time::Duration;

pub fn filter_id(side: usize) -> Id {
    Id::new(("filter", side))
}

fn path_id(side: usize) -> Id {
    Id::new(("path", side))
}

pub fn show(
    ui: &mut Ui,
    area: Rect,
    side: usize,
    pane: &mut Pane,
    shared: &Shared,
    thumbnails: &mut Thumbnails,
    acts: &mut Vec<Act>,
) {
    let is_active = side == shared.active;
    let p = palette(ui);
    let radius = CornerRadius::same(theme::PANE_RADIUS);
    ui.painter().rect_filled(area, radius, p.surface);

    let mut ui = ui.new_child(UiBuilder::new().max_rect(area.shrink(1.0)).id_salt(side));
    let ui = &mut ui;
    ui.set_clip_rect(area);
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    let has_menu = side == 0 && !shared.settings.toolbar;
    tabs(ui, side, pane, shared, has_menu, acts);
    path_bar(ui, side, pane, shared, acts);
    // Both are needed at the same time.
    let (tab, widths) = (&mut pane.tabs[pane.active], &mut pane.widths);

    let has_filter_bar = shared.filtering == Some(side) || !tab.filter().is_empty();
    let mut rest = ui.available_rect_before_wrap();
    rest.min.y += files::HEADER;
    let above_status = rest.split_top_bottom_at_y(rest.bottom() - 30.0);
    rest = above_status.0;
    // The brief view shows only names. A line of its own tells more about one item.
    let mut about = Rect::NOTHING;
    if tab.view() == View::Brief {
        (rest, about) = rest.split_top_bottom_at_y(rest.bottom() - files::about::LINE);
    }
    let (above, bar) = match has_filter_bar {
        true => rest.split_top_bottom_at_y(rest.bottom() - 38.0),
        false => (rest, Rect::NOTHING),
    };
    rest = above;
    files::header(ui, rest, side, tab, shared.settings, widths, acts);
    if has_filter_bar {
        ui.scope_builder(UiBuilder::new().max_rect(bar), |ui| {
            filter_bar(ui, side, tab, acts)
        });
    }
    ui.scope_builder(UiBuilder::new().max_rect(rest), |ui| {
        let list = files::List {
            side,
            is_active,
            has_menu: shared.has_menu,
            has_system_menu: shared.has_system_menu,
            settings: shared.settings,
            widths,
            thumbnails,
            acts,
        };
        files::list(ui, tab, list);
    });
    let lines = about.union(above_status.1);
    ui.painter()
        .hline(lines.x_range(), lines.top(), Stroke::new(1.0_f32, p.border));
    if about.is_positive() {
        // A bit closer to the line below it than to the list
        let area = about.shrink2(vec2(12.0, 0.0)).translate(vec2(0.0, 3.0));
        files::about::cursor_line(ui, area, tab);
    }
    status(ui, above_status.1, tab);

    // A folder that takes long
    if let Some((to, elapsed)) = tab.destination()
        && elapsed > Duration::from_millis(300)
    {
        loading_note(ui, rest, to, tab.arrived());
    }

    // On top of everything, so that nothing covers the line.
    let color = if is_active { p.accent } else { p.border };
    let stroke = Stroke::new(if is_active { 1.5_f32 } else { 1.0 }, color);
    ui.painter()
        .rect_stroke(area, radius, stroke, StrokeKind::Inside);
}

fn loading_note(ui: &mut Ui, area: Rect, to: &Location, items: usize) {
    let p = palette(ui);
    let text = format!("{}  {}", t().loading, format::location(to));
    let width = (area.width() - 32.0).min(420.0);
    let place = Rect::from_center_size(area.center_top() + vec2(0.0, 44.0), vec2(width, 52.0));
    ui.painter().rect_filled(place, 8.0, p.raised);
    let stroke = Stroke::new(1.0_f32, p.border);
    ui.painter()
        .rect_stroke(place, 8.0, stroke, StrokeKind::Inside);
    let inner = place.shrink2(vec2(14.0, 6.0));
    let (first, second) = inner.split_top_bottom_at_fraction(0.5);
    let spinner = Rect::from_center_size(first.left_center() + vec2(8.0, 0.0), Vec2::splat(14.0));
    ui.put(spinner, egui::Spinner::new().size(14.0));
    let first = first.with_min_x(first.left() + 24.0);
    line(ui, first, &text, theme::medium(13.0), p.text, Align::Min);
    let second = second.with_min_x(second.left() + 24.0);
    let mut text = t().stop_loading.to_owned();
    if items > 0 {
        let items = fill(t().items_so_far, &[&format::exact(items as u64)]);
        text = format!("{items}  ·  {text}");
    }
    let small = FontId::proportional(12.0);
    line(ui, second, &text, small, p.dim, Align::Min);
}

fn tabs(
    ui: &mut Ui,
    side: usize,
    pane: &Pane,
    shared: &Shared,
    has_menu: bool,
    acts: &mut Vec<Act>,
) {
    let p = palette(ui);
    let is_active = side == shared.active;
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    let radius = CornerRadius {
        nw: theme::PANE_RADIUS,
        ne: theme::PANE_RADIUS,
        ..CornerRadius::ZERO
    };
    ui.painter()
        .rect_filled(bar, radius, p.raised.gamma_multiply(0.6));
    let mut bar = bar.shrink2(vec2(6.0, 5.0));
    if has_menu {
        const MENU: f32 = 28.0;
        let area =
            Rect::from_center_size(bar.left_center() + vec2(MENU / 2.0, 0.0), Vec2::splat(MENU));
        let mut ui = ui.new_child(UiBuilder::new().max_rect(area));
        super::toolbar::menu_button(&mut ui, MENU, acts);
        bar.min.x += MENU + 4.0;
    }
    let room = bar.width() - 30.0;
    let count = pane.tabs.len();
    let width = ((room / count as f32) - 4.0).clamp(24.0, 190.0);
    drop_tab(ui, side, bar, width, count, acts);
    for (index, tab) in pane.tabs.iter().enumerate() {
        let left = bar.left() + (width + 4.0) * index as f32;
        let area = Rect::from_min_size(egui::pos2(left, bar.top()), vec2(width, bar.height()));
        let title = title(tab);
        let is_shown = index == pane.active;
        let id = Id::new(("tab", side, index));
        let response = ui.interact(area, id, Sense::click_and_drag());
        response.widget_info(|| {
            let locked = tab.is_locked.then(|| fill(t().locked_tab, &[&title]));
            let label = locked.as_ref().unwrap_or(&title);
            WidgetInfo::selected(WidgetType::SelectableLabel, true, is_shown, label)
        });
        // The last tab of a pane has to stay in it.
        if count > 1 {
            response.dnd_set_drag_payload(DraggedTab { side, index });
        }
        let radius = CornerRadius::same(theme::RADIUS);
        if is_shown {
            ui.painter().rect_filled(area, radius, p.surface);
            let stroke = Stroke::new(1.0_f32, p.border);
            ui.painter()
                .rect_stroke(area, radius, stroke, StrokeKind::Inside);
        } else if response.hovered() {
            ui.painter().rect_filled(area, radius, p.hover);
        }
        let color = match (is_shown, is_active) {
            (true, true) => p.text,
            (true, false) => p.dim,
            (false, _) => p.faint,
        };
        let mut inner = area.shrink2(vec2(9.0, 0.0));
        let glyph = Rect::from_min_size(inner.min, vec2(16.0, inner.height()));
        let symbol = if tab.is_locked {
            icon::LOCK_SIMPLE
        } else if let Some((symbol, _)) = source(tab) {
            symbol
        } else if tab.location.fs.caps().has(Caps::LOCAL) {
            icon::FOLDER_SIMPLE
        } else if tab.location.file().is_some() {
            icon::FILE_ZIP
        } else {
            icon::GLOBE_SIMPLE
        };
        line(
            ui,
            glyph,
            symbol,
            FontId::proportional(14.0),
            color,
            Align::Min,
        );
        inner.min.x += 20.0;
        let is_near = is_shown || response.contains_pointer();
        let can_close = pane.can_close(index) && width > 60.0 && is_near;
        if can_close {
            inner.max.x -= 14.0;
        }
        line(ui, inner, &title, theme::medium(12.5), color, Align::Min);
        if response.clicked() {
            acts.push(Act::SelectTab(side, index));
        }
        if response.middle_clicked() {
            acts.push(Act::CloseTab(side, index));
        }
        let response = response.on_hover_text(format::location(&tab.location));
        response.context_menu(|ui| tab_menu(ui, side, index, pane, acts));
        // The first click has selected the tab.
        Popup::menu(&response)
            .id(id.with("favorites"))
            .open_memory(
                response
                    .double_clicked()
                    .then_some(SetOpenCommand::Bool(true)),
            )
            .show(|ui| favorites(ui, side, tab, shared, acts));
        if can_close {
            let place = egui::pos2(area.right() - 14.0, area.center().y);
            let place = Rect::from_center_size(place, Vec2::splat(18.0));
            let mut ui = ui.new_child(UiBuilder::new().max_rect(place).id_salt(("close", index)));
            if icon_button(&mut ui, icon::X, t().cmd_close_tab, 18.0).clicked() {
                acts.push(Act::CloseTab(side, index));
            }
        }
    }
    let left = bar.left() + (width + 4.0) * count as f32;
    let place = Rect::from_min_size(egui::pos2(left, bar.top()), Vec2::splat(bar.height()));
    let mut ui = ui.new_child(UiBuilder::new().max_rect(place).id_salt("add"));
    if icon_button(&mut ui, icon::PLUS, t().cmd_new_tab, bar.height()).clicked() {
        acts.push(Act::NewTab(side, pane.tab().location.clone()));
    }
}

/// A tab that the mouse is moving.
struct DraggedTab {
    side: usize,
    index: usize,
}

/// Shows where a dragged tab goes, and puts it there in the end.
fn drop_tab(ui: &Ui, side: usize, bar: Rect, width: f32, count: usize, acts: &mut Vec<Act>) {
    let area = bar.expand2(vec2(6.0, 5.0));
    let response = ui.interact(area, Id::new(("tabs", side)), Sense::hover());
    let Some(pointer) = ui.ctx().pointer_latest_pos() else {
        return;
    };
    // The gap that is nearest
    let step = width + 4.0;
    let gap = ((pointer.x - bar.left()) / step).round().max(0.0) as usize;
    let gap = gap.min(count);
    let is_change = |tab: &DraggedTab| tab.side != side || gap < tab.index || gap > tab.index + 1;
    if let Some(tab) = response.dnd_release_payload::<DraggedTab>() {
        if is_change(&tab) {
            let from = (tab.side, tab.index);
            let to = (side, gap);
            acts.push(Act::MoveTab { from, to });
        }
    } else if response
        .dnd_hover_payload::<DraggedTab>()
        .is_some_and(|tab| is_change(&tab))
    {
        let x = bar.left() + step * gap as f32 - 2.0;
        let stroke = Stroke::new(2.0_f32, palette(ui).accent);
        // Above the tabs that are drawn later
        let layer = egui::LayerId::new(egui::Order::Tooltip, response.id);
        let painter = ui.ctx().layer_painter(layer);
        painter.vline(x, bar.y_range(), stroke);
    }
}

/// What can be done with one of the tabs.
fn tab_menu(ui: &mut Ui, side: usize, index: usize, pane: &Pane, acts: &mut Vec<Act>) {
    use super::bars::entry;
    ui.spacing_mut().item_spacing.y = 2.0;
    let tab = &pane.tabs[index];
    let keys = |command: Command| command.keys(ui.ctx());
    let keys = [
        keys(Command::NewTab),
        keys(Command::RenameTab),
        keys(Command::LockTab),
        keys(Command::CloseTab),
    ];
    if entry(ui, icon::PLUS, t().cmd_new_tab, &keys[0]).clicked() {
        acts.push(Act::NewTab(side, tab.location.clone()));
    }
    if entry(ui, icon::TAG, t().cmd_rename_tab, &keys[1]).clicked() {
        acts.push(Act::AskTabName(side, index));
    }
    let (symbol, title) = if tab.is_locked {
        (icon::LOCK_SIMPLE_OPEN, t().unlock_tab)
    } else {
        (icon::LOCK_SIMPLE, t().lock_tab)
    };
    if entry(ui, symbol, title, &keys[2]).clicked() {
        acts.push(Act::LockTab(side, index));
    }
    ui.add_enabled_ui(pane.can_close(index), |ui| {
        if entry(ui, icon::X, t().cmd_close_tab, &keys[3]).clicked() {
            acts.push(Act::CloseTab(side, index));
        }
    });
}

/// The favourites, to show one of them in the active tab, which is this one.
fn favorites(ui: &mut Ui, side: usize, tab: &Tab, shared: &Shared, acts: &mut Vec<Act>) {
    use super::bars::{entry, long_menu_above};
    /// For the last entry and the line above it.
    const REST: f32 = 44.0;
    /// More letters would make the menu too wide.
    const MOST: usize = 40;
    ui.spacing_mut().item_spacing.y = 2.0;
    let here = tab.visit();
    long_menu_above(ui, REST, |ui| {
        let mut is_empty = true;
        for favorite in &shared.settings.favorites {
            let Some(words) = favorite.words(shared.network) else {
                continue;
            };
            is_empty = false;
            let symbol = super::sidebar::favorite_icon(words.is_on_server);
            let (name, folder) = (&words.name, &words.folder);
            let (name, folder) = (format::start_of(name, MOST), format::end_of(folder, MOST));
            if entry(ui, symbol, &name, &folder).clicked() {
                acts.push(Act::OpenFavorite(side, favorite.clone(), false));
            }
        }
        if is_empty {
            super::note(ui, t().no_favorites);
        }
    });
    ui.separator();
    let mut favorites = shared.settings.favorites.iter();
    let title = match favorites.any(|known| known.leads_to(&here, shared.network)) {
        true => t().cmd_unfavorite,
        false => t().cmd_favorite,
    };
    let command = Command::Favorite;
    if entry(ui, command.icon(), title, &command.keys(ui.ctx())).clicked() {
        acts.push(Act::Activate(side));
        acts.push(Act::Run(command));
    }
}

/// Icon and explanation of a list that is not just a folder.
fn source(tab: &Tab) -> Option<(&'static str, &'static str)> {
    match tab.source() {
        Source::Folder => None,
        Source::Places(_) => Some((icon::MAGNIFYING_GLASS, t().results)),
        Source::Below => Some((Command::Flat.icon(), Command::Flat.title())),
    }
}

pub fn title(tab: &Tab) -> String {
    if tab.label.is_empty() {
        usual_title(tab)
    } else {
        tab.label.clone()
    }
}

/// Name of the folder, or of the server at its top.
pub fn usual_title(tab: &Tab) -> String {
    if let Source::Places(_) = tab.source() {
        return t().results.to_owned();
    }
    let file = tab.location.file();
    let name = file.as_ref().and_then(|file| file.path.name());
    match tab.location.path.name().or(name) {
        Some(name) => ferro_vfs::names::display(name).into_owned(),
        None if !tab.location.fs.caps().has(Caps::LOCAL) => tab.location.fs.label(),
        None if cfg!(windows) => t().computer.to_owned(),
        None => "/".to_owned(),
    }
}

/// A button next to the path, for the pane it is in.
fn path_button(ui: &mut Ui, side: usize, command: Command, acts: &mut Vec<Act>) {
    if icon_button(ui, command.icon(), command.title(), 28.0).clicked() {
        acts.push(Act::Activate(side));
        acts.push(Act::Run(command));
    }
}

/// Shows the view of the pane and lets the user choose another one.
fn view_button(ui: &mut Ui, side: usize, view: View, size: ThumbnailSize, acts: &mut Vec<Act>) {
    let views = [
        (View::Details, Command::Details),
        (View::Brief, Command::Brief),
        (View::Thumbnails, Command::Thumbnails),
    ];
    let shown = views.iter().find(|(known, _)| *known == view);
    let symbol = shown.map_or(icon::ROWS, |(_, command)| command.icon());
    let button = icon_button(ui, symbol, t().view_as, 28.0);
    egui::Popup::menu(&button).show(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for (_, command) in views {
            let before = acts.len();
            super::bars::command_item(ui, command, acts);
            if acts.len() > before {
                // Commands are for the active pane.
                acts.insert(before, Act::Activate(side));
            }
        }
        if view == View::Thumbnails {
            ui.separator();
            for option in ThumbnailSize::ALL {
                let title = super::settings::size_title(option);
                if ui.radio(option == size, title).clicked() {
                    acts.push(Act::SetThumbnailSize(option));
                    ui.close();
                }
            }
        }
    });
}

fn path_bar(ui: &mut Ui, side: usize, pane: &mut Pane, shared: &Shared, acts: &mut Vec<Act>) {
    let bar = Frame::new().inner_margin(Margin::symmetric(6, 5));
    bar.show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.set_height(28.0);
            ui.spacing_mut().item_spacing.x = 2.0;
            let tab = pane.tab();
            for (command, enabled) in [
                (Command::Back, tab.can_go_back()),
                (Command::Forward, tab.can_go_forward()),
                (Command::Parent, tab.has_parent()),
            ] {
                ui.add_enabled_ui(enabled, |ui| path_button(ui, side, command, acts));
            }
            ui.add_space(4.0);

            // The path is more important than buttons, which are also in the menu.
            const PATH: f32 = 84.0;
            let room = ((ui.available_width() - PATH) / 30.0).max(0.0) as usize;
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if room >= 4 {
                    path_button(ui, side, Command::Refresh, acts);
                }
                if room >= 2 {
                    path_button(ui, side, Command::Filter, acts);
                }
                if room >= 1 {
                    let size = shared.settings.thumbnail_size;
                    view_button(ui, side, pane.tab().view(), size, acts);
                }
                let fs = &pane.tab().location.fs;
                if room >= 1 && shared.archives.with_options(fs).is_some() {
                    path_button(ui, side, Command::ArchiveOptions, acts);
                }
                if room >= 3 {
                    let here = pane.tab().visit();
                    let mut favorites = shared.settings.favorites.iter();
                    let is_favorite = favorites.any(|known| known.leads_to(&here, shared.network));
                    let title = if is_favorite {
                        t().cmd_unfavorite
                    } else {
                        t().cmd_favorite
                    };
                    let star = super::icon_button_at(ui, icon::STAR, title, 28.0, is_favorite);
                    if star.clicked() {
                        acts.push(Act::Activate(side));
                        acts.push(Act::Run(Command::Favorite));
                    }
                }
                if shared.is_together {
                    // Whoever wonders why the other side changes sees it here.
                    let (sign, title) = (Command::Together.icon(), Command::Together.title());
                    if super::icon_button_at(ui, sign, title, 28.0, true).clicked() {
                        acts.push(Act::Run(Command::Together));
                    }
                }
                ui.add_space(4.0);
                let area = ui.available_rect_before_wrap();
                if pane.path_edit.is_some() {
                    edit_path(ui, area, side, pane, acts);
                } else {
                    crumbs(ui, area, side, pane, acts);
                }
            });
        });
    });
}

fn edit_path(ui: &mut Ui, area: Rect, side: usize, pane: &mut Pane, acts: &mut Vec<Act>) {
    let id = path_id(side);
    let is_new = ui.memory(|memory| memory.focused() != Some(id)) && {
        let marker = id.with("open");
        let was_open = ui.data_mut(|data| data.get_temp::<bool>(marker));
        ui.data_mut(|data| data.insert_temp(marker, true));
        was_open != Some(true)
    };
    let Some(text) = &mut pane.path_edit else {
        return;
    };
    let edit = TextEdit::singleline(text)
        .margin(Margin::symmetric(8, 5))
        .desired_width(area.width());
    let field = |ui: &mut Ui| fields::text(ui, id, edit).response.response;
    let response = ui.put(area, field);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::TextEdit, true, t().path));
    if is_new {
        response.request_focus();
        select_all(ui, id, pane.path_edit.as_deref().unwrap_or_default());
        return;
    }
    if response.lost_focus() {
        if ui.input(|input| input.key_pressed(Key::Enter)) {
            let text = pane.path_edit.take().unwrap_or_default();
            acts.push(Act::GoToText(side, text));
        }
        pane.path_edit = None;
    }
    if pane.path_edit.is_none() {
        ui.data_mut(|data| data.remove::<bool>(id.with("open")));
    }
}

/// Selects the text of a field, so that typing replaces it.
pub fn select_all(ui: &Ui, id: Id, text: &str) {
    select(ui, id, 0, text.chars().count());
}

pub fn select(ui: &Ui, id: Id, from: usize, to: usize) {
    use egui::text::{CCursor, CCursorRange};
    let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
    let range = CCursorRange::two(CCursor::new(from), CCursor::new(to));
    state.cursor.set_char_range(Some(range));
    state.store(ui.ctx(), id);
}

/// The folders on the way to a place, with their names. An archive is one of them.
fn parts(location: &Location) -> Vec<(String, Location)> {
    let mut place = Location::new(location.fs.clone(), VPath::root());
    let mut parts = match location.file() {
        Some(file) => {
            let mut parts = parts(&file);
            // Not the file itself, but what is in it.
            if let Some((name, target)) = parts.last_mut() {
                *name = format!("{}  {name}", icon::FILE_ZIP);
                *target = place.clone();
            }
            parts
        }
        None => {
            let name = if !location.fs.caps().has(Caps::LOCAL) {
                format!("{}  {}", icon::GLOBE_SIMPLE, location.fs.label())
            } else if cfg!(windows) {
                icon::DESKTOP.to_owned()
            } else {
                icon::HARD_DRIVE.to_owned()
            };
            vec![(name, place.clone())]
        }
    };
    for segment in location.path.segments() {
        place = place.child(segment);
        let name = ferro_vfs::names::display(segment).into_owned();
        parts.push((name, place.clone()));
    }
    parts
}

fn crumbs(ui: &mut Ui, area: Rect, side: usize, pane: &mut Pane, acts: &mut Vec<Act>) {
    let p = palette(ui);
    let location = &pane.tab().location;
    let background = ui.interact(area, Id::new(("crumbs", side)), Sense::click());
    let radius = CornerRadius::same(theme::RADIUS);
    ui.painter().rect_filled(area, radius, p.raised);
    if background.hovered() {
        let stroke = Stroke::new(1.0_f32, p.border);
        ui.painter()
            .rect_stroke(area, radius, stroke, StrokeKind::Inside);
    }

    let mut parts = parts(location);
    let source = source(pane.tab());
    // The room here is for the path.
    if let Some((symbol, _)) = source {
        parts.push((symbol.to_owned(), location.clone()));
    }

    // The last folders matter most.
    let font = FontId::proportional(13.0);
    let strong = theme::medium(13.0);
    const GAP: f32 = 14.0;
    const MARGIN: f32 = 6.0;
    let widths: Vec<_> = parts
        .iter()
        .map(|(text, _)| text_width(ui, text, strong.clone()) + 2.0 * MARGIN)
        .collect();
    let room = area.width() - 12.0;
    let mut first = parts.len() - 1;
    let mut used = widths[first];
    while first > 0 {
        let needed = used + GAP + widths[first - 1] + if first > 1 { 26.0 } else { 0.0 };
        if needed > room {
            break;
        }
        used += GAP + widths[first - 1];
        first -= 1;
    }

    let mut left = area.left() + 4.0;
    let place = |left: f32, width: f32| {
        Rect::from_min_size(
            egui::pos2(left, area.top() + 2.0),
            vec2(width, area.height() - 4.0),
        )
    };
    if first > 0 {
        let mut ui = ui.new_child(UiBuilder::new().max_rect(place(left, 24.0)).id_salt("more"));
        let more = icon_button(&mut ui, icon::DOTS_THREE, t().more_folders, 24.0);
        egui::Popup::menu(&more).show(|ui| {
            super::bars::long_menu(ui, |ui| {
                for (text, place) in parts[..first].iter().rev() {
                    if ui.button(text).clicked() {
                        acts.push(Act::GoToPlace(side, place.clone()));
                    }
                }
            });
        });
        left += 24.0;
    }
    for (index, (text, target)) in parts.iter().enumerate().skip(first) {
        if index > 0 {
            let caret = place(left, GAP);
            line(
                ui,
                caret,
                icon::CARET_RIGHT,
                FontId::proportional(10.0),
                p.faint,
                Align::Center,
            );
            left += GAP;
        }
        let width = widths[index].min(area.right() - left - 2.0);
        let spot = place(left, width);
        left += width;
        let is_last = index + 1 == parts.len();
        let mut response = ui.interact(spot, Id::new(("crumb", side, index)), Sense::click());
        let source = source.filter(|_| is_last).map(|(_, name)| name);
        let label = source.unwrap_or(text);
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Link, true, label));
        if let Some(name) = source {
            response = response.on_hover_text(name);
        }
        if response.hovered() {
            ui.painter().rect_filled(spot, radius, p.hover);
        }
        let (font, color) = if is_last {
            (strong.clone(), p.text)
        } else {
            (font.clone(), p.dim)
        };
        line(
            ui,
            spot.shrink2(vec2(MARGIN, 0.0)),
            text,
            font,
            color,
            Align::Min,
        );
        if response.clicked() && source.is_none() {
            acts.push(Act::GoToPlace(side, target.clone()));
        }
        if let Some(dragged) = response.dnd_release_payload::<Dragged>() {
            acts.push(Act::Dropped(dragged, target.clone()));
        }
    }
    if background.on_hover_text(t().cmd_go_to).clicked() {
        acts.push(Act::Activate(side));
        acts.push(Act::Run(Command::GoTo));
    }
}

fn filter_bar(ui: &mut Ui, side: usize, tab: &mut Tab, acts: &mut Vec<Act>) {
    let p = palette(ui);
    let top = ui.max_rect().top();
    let edge = Stroke::new(1.0_f32, p.border);
    ui.painter().hline(ui.max_rect().x_range(), top, edge);
    let bar = Frame::new().inner_margin(Margin::symmetric(10, 5));
    bar.show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.set_height(28.0);
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(
                egui::RichText::new(icon::FUNNEL)
                    .color(p.accent_text)
                    .size(15.0),
            );
            let mut text = tab.filter().to_owned();
            let edit = TextEdit::singleline(&mut text)
                .hint_text("*.txt; *.md | draft*")
                // The main window reacts to these keys.
                .return_key(None)
                .margin(Margin::symmetric(8, 5))
                .desired_width(ui.available_width() - 36.0);
            let response = fields::text(ui, filter_id(side), edit).response.response;
            response.widget_info(|| {
                WidgetInfo::labeled(WidgetType::TextEdit, true, Command::Filter.title())
            });
            tab.set_filter(text);
            if icon_button(ui, icon::X, t().close, 26.0).clicked() {
                acts.push(Act::EndFilter(side));
            }
        });
    });
}

/// The number of items and the free space.
fn status(ui: &Ui, area: Rect, tab: &Tab) {
    let p = palette(ui);
    let mut area = area.shrink2(vec2(12.0, 0.0));
    let font = FontId::proportional(12.0);
    if let Some(space) = tab.space.filter(|space| space.total > 0) {
        let texts = [&format::size(space.free), &format::size(space.total)];
        let text = fill(t().free_of, &[texts[0], texts[1]]);
        let width = text_width(ui, &text, font.clone());
        if width + 200.0 < area.width() {
            let place = line(ui, area, &text, font.clone(), p.dim, Align::Max);
            let bar = Rect::from_center_size(
                egui::pos2(place.left() - 34.0, area.center().y),
                vec2(48.0, 4.0),
            );
            gauge(ui, bar, 1.0 - space.free as f32 / space.total as f32);
            area.max.x = bar.left() - 12.0;
        }
    }
    let count = tab.shown_count();
    let (text, color) = if tab.marked_count() > 0 {
        let size = format::size(tab.marked_size());
        let text = fill(t().marked, &[&tab.marked_count(), &count, &size]);
        (text, p.accent_text)
    } else if count == 1 {
        (t().one_item.to_owned(), p.dim)
    } else {
        (fill(t().items, &[&count]), p.dim)
    };
    let place = line(ui, area, &text, font.clone(), color, Align::Min);
    if tab.unreadable > 0 {
        let rest = area.with_min_x(place.right() + 14.0);
        let text = fill(t().folders_missing, &[&tab.unreadable]);
        line(ui, rest, &text, font, p.danger, Align::Min);
    }
}

/// A bar that shows how full something is.
pub fn gauge(ui: &Ui, area: Rect, part: f32) {
    let p = palette(ui);
    let part = part.clamp(0.0, 1.0);
    let radius = area.height() / 2.0;
    ui.painter().rect_filled(area, radius, p.border);
    let color = match part {
        0.95.. => p.danger,
        0.85.. => p.warning,
        _ => p.folder,
    };
    let filled = Rect::from_min_size(area.min, vec2(area.width() * part, area.height()));
    ui.painter().rect_filled(filled, radius, color);
}
