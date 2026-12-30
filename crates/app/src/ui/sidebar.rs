//! Places, drives and servers next to the panes.

use super::{icon_button, line, pane::gauge};
use crate::{
    app::{Act, Shared},
    drives::{Drive, Wish},
    favorites::{Favorite, Words},
    format,
    i18n::{fill, t},
    keys::Command,
    network::Site,
    pane::local,
    theme::{self, palette},
    ui::files::Dragged,
    visits::Visit,
};
use egui::{
    Align, CornerRadius, DragAndDrop, FontId, LayerId, Order, Rect, Response, ScrollArea, Sense,
    Stroke, Ui, UiBuilder, Vec2, WidgetInfo, WidgetType, vec2,
};
use egui_phosphor::regular as icon;
use ferro_vfs::VPath;
use ferro_volumes::{Kind, Protection};
use std::sync::Arc;

const ROW: f32 = 28.0;

/// A folder that every user has.
pub struct Place {
    pub icon: &'static str,
    /// Which text to show, because the language can change.
    pub name: fn() -> &'static str,
    pub path: VPath,
}

pub fn places() -> Vec<Place> {
    use ferro_vfs::LocalFs;
    type Name = fn() -> &'static str;
    let known: [(&str, Name, Option<std::path::PathBuf>); 5] = [
        (icon::HOUSE, || t().home, dirs::home_dir()),
        (icon::DESKTOP, || t().desktop, dirs::desktop_dir()),
        (icon::FILE_TEXT, || t().documents, dirs::document_dir()),
        (
            icon::DOWNLOAD_SIMPLE,
            || t().downloads,
            dirs::download_dir(),
        ),
        (icon::IMAGE, || t().pictures, dirs::picture_dir()),
    ];
    let mut places: Vec<Place> = Vec::new();
    for (icon, name, path) in known {
        let Some(path) = path.filter(|path| path.is_dir()) else {
            continue;
        };
        let path = LocalFs::from_native(&path);
        // Where such a folder does not exist, the system names the home folder.
        if !places.iter().any(|place| place.path == path) {
            places.push(Place { icon, name, path });
        }
    }
    places
}

pub fn show(ui: &mut Ui, shared: &Shared, acts: &mut Vec<Act>) {
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        heading(ui, t().places);
        for place in shared.places {
            folder(ui, place.icon, (place.name)(), &place.path, shared, acts);
        }
        let (trash, _) = item(ui, icon::TRASH, t().trash, ROW, false, false, 0);
        if trash.clicked() {
            acts.push(Act::Run(Command::OpenTrash));
        }
        if !shared.settings.favorites.is_empty() {
            heading(ui, t().favorites);
            show_favorites(ui, shared, acts);
        }
        if !shared.drives.list.is_empty() {
            heading(ui, t().drives);
            for drive in &shared.drives.list {
                show_drive(ui, drive, shared, acts);
            }
        }
        if shared.network.is_available() {
            heading(ui, t().network);
            for site in &shared.network.sites {
                show_site(ui, site, true, shared, acts);
            }
            let sites = &shared.network.sites;
            for session in &shared.network.sessions {
                if !sites.iter().any(|site| site.id == session.site.id) {
                    show_site(ui, &session.site, false, shared, acts);
                }
            }
            let (response, _) = item(ui, icon::PLUS, t().new_connection, ROW, false, true, 0);
            if response.clicked() {
                acts.push(Act::Run(Command::Connect));
            }
        }
        ui.add_space(8.0);
    });
}

/// What a favourite looks like in lists.
pub fn favorite_icon(is_on_server: bool) -> &'static str {
    match is_on_server {
        true => icon::HARD_DRIVES,
        false => icon::STAR,
    }
}

/// The place in the list of a favourite that the mouse is moving.
struct DraggedFavorite(usize);

fn show_favorites(ui: &mut Ui, shared: &Shared, acts: &mut Vec<Act>) {
    let favorites = shared.settings.favorites.iter().enumerate();
    // Those without words are for connections that somebody else has removed.
    let favorites: Vec<_> = favorites
        .filter_map(|(index, one)| Some((index, one, one.words(shared.network)?)))
        .collect();
    let places: Vec<usize> = favorites.iter().map(|(index, ..)| *index).collect();
    drop_favorite(ui, &places, acts);
    for (index, favorite, words) in favorites {
        show_favorite(ui, index, favorite, words, shared, acts);
    }
}

/// Shows where a dragged favourite goes, and puts it there in the end. This is for the rows
/// that come next, which have these places in the list.
fn drop_favorite(ui: &Ui, places: &[usize], acts: &mut Vec<Act>) {
    // Asking for something else than what is dragged would lose it.
    if !DragAndDrop::has_payload_of_type::<DraggedFavorite>(ui.ctx()) {
        return;
    }
    let size = vec2(ui.available_width(), ROW * places.len() as f32);
    let area = Rect::from_min_size(ui.cursor().min, size);
    let response = ui.interact(area, ui.id().with("favorites"), Sense::hover());
    let Some(pointer) = ui.ctx().pointer_latest_pos() else {
        return;
    };
    // The gap that is nearest
    let gap = ((pointer.y - area.top()) / ROW).round().max(0.0) as usize;
    let gap = gap.min(places.len());
    let last = places.last().map_or(0, |last| last + 1);
    let to = places.get(gap).copied().unwrap_or(last);
    let is_change = |from: usize| to != from && to != from + 1;
    if let Some(from) = response.dnd_release_payload::<DraggedFavorite>() {
        if is_change(from.0) {
            acts.push(Act::MoveFavorite(from.0, to));
        }
    } else if let Some(from) = response.dnd_hover_payload::<DraggedFavorite>()
        && is_change(from.0)
    {
        let y = area.top() + ROW * gap as f32;
        let stroke = Stroke::new(2.0_f32, palette(ui).accent);
        // Above the rows that are drawn later
        let layer = LayerId::new(Order::Tooltip, response.id);
        let painter = ui.ctx().layer_painter(layer);
        painter.hline(area.shrink2(vec2(6.0, 0.0)).x_range(), y, stroke);
    }
}

fn show_favorite(
    ui: &mut Ui,
    index: usize,
    favorite: &Favorite,
    words: Words,
    shared: &Shared,
    acts: &mut Vec<Act>,
) {
    let symbol = favorite_icon(words.is_on_server);
    let is_here = favorite.leads_to(&Visit::new(&shared.here, false), shared.network);
    let is_offline = words.is_offline;
    let (response, _) = item(ui, symbol, &words.name, ROW, is_here, is_offline, 0);
    let response = response.interact(Sense::drag());
    response.dnd_set_drag_payload(DraggedFavorite(index));
    let is_new_tab = response.middle_clicked() && !is_offline;
    if response.clicked() || is_new_tab {
        let favorite = favorite.clone();
        acts.push(Act::OpenFavorite(shared.active, favorite, is_new_tab));
    }
    if let Some(folder) = favorite.location(shared.network)
        && let Some(dragged) = response.dnd_release_payload::<Dragged>()
    {
        acts.push(Act::Dropped(dragged.side, folder));
    }
    response.context_menu(|ui| {
        if ui.button(t().edit).clicked() {
            acts.push(Act::EditFavorite(favorite.clone()));
        }
        if ui.button(t().cmd_unfavorite).clicked() {
            acts.push(Act::RemoveFavorite(index));
        }
    });
    if !words.address.is_empty() {
        response.on_hover_text(words.address);
    }
}

/// A server, whether connected or not.
fn show_site(ui: &mut Ui, site: &Site, is_saved: bool, shared: &Shared, acts: &mut Vec<Act>) {
    let session = shared.network.session(site.id);
    let is_here = session.is_some_and(|session| Arc::ptr_eq(&session.fs, &shared.here.fs));
    let is_connected = session.is_some();
    let name = shared.network.title(site);
    let symbol = icon::HARD_DRIVES;
    let buttons = usize::from(is_connected);
    let (response, row) = item(ui, symbol, &name, ROW, is_here, !is_connected, buttons);
    if let Some(session) = session {
        let corner = egui::pos2(row.right() - 20.0, row.top() + 2.0);
        let place = Rect::from_min_size(corner, Vec2::splat(24.0));
        let mut ui = ui.new_child(UiBuilder::new().max_rect(place).id_salt(site.id));
        let label = format!("{} {name}", t().disconnect);
        if icon_button(&mut ui, icon::PLUGS, &label, 24.0).clicked() {
            acts.push(Act::Disconnect(site.id));
        }
        if response.clicked() {
            acts.push(Act::GoHere(session.home()));
        }
        if response.middle_clicked() {
            acts.push(Act::NewTabHere(session.home()));
        }
        if let Some(dragged) = response.dnd_release_payload::<Dragged>() {
            acts.push(Act::Dropped(dragged.side, session.home()));
        }
    } else if response.clicked() {
        acts.push(Act::OpenSite(site.clone()));
    }
    response.context_menu(|ui| {
        if is_connected {
            if ui.button(t().disconnect).clicked() {
                acts.push(Act::Disconnect(site.id));
            }
        } else if ui.button(t().connect).clicked() {
            acts.push(Act::OpenSite(site.clone()));
        }
        let favorite = match session {
            Some(session) if !is_saved => {
                let mut home = Visit::new(&session.home(), false);
                home.site = Some(site.id);
                Favorite::folder(home)
            }
            _ => Favorite::connection(site.id),
        };
        let mut favorites = shared.settings.favorites.iter();
        if let Some(index) = favorites.position(|known| known.way == favorite.way) {
            if ui.button(t().cmd_unfavorite).clicked() {
                acts.push(Act::RemoveFavorite(index));
            }
        } else if ui.button(t().cmd_favorite).clicked() {
            acts.push(Act::AddFavorite(favorite));
        }
        if is_saved {
            if ui.button(t().edit).clicked() {
                acts.push(Act::EditSite(site.clone()));
            }
            if ui.button(t().remove).clicked() {
                acts.push(Act::AskForget(site.clone()));
            }
        }
    });
    if let Some(session) = session {
        response.on_hover_text(session.fs.label());
    }
}

fn heading(ui: &mut Ui, text: &str) {
    let size = vec2(ui.available_width(), 32.0);
    let (area, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, text));
    let area = area.shrink2(vec2(10.0, 0.0)).translate(vec2(0.0, 4.0));
    let color = palette(ui).faint;
    line(ui, area, text, theme::semibold(11.5), color, Align::Min);
}

/// A row with an icon. Returns the place right of the text for more.
fn item(
    ui: &mut Ui,
    symbol: &str,
    label: &str,
    height: f32,
    is_here: bool,
    is_faded: bool,
    buttons: usize,
) -> (Response, Rect) {
    let p = palette(ui);
    let size = vec2(ui.available_width(), height);
    let (area, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, is_here, label));
    let radius = CornerRadius::same(theme::RADIUS);
    if is_here {
        ui.painter().rect_filled(area, radius, p.accent_fill());
    } else if response.contains_pointer() {
        ui.painter().rect_filled(area, radius, p.hover);
    }
    let inner = area.shrink2(vec2(10.0, 0.0));
    let row = Rect::from_min_size(inner.min, vec2(inner.width(), ROW));
    let glyph = Rect::from_min_size(row.min, vec2(18.0, row.height()));
    let color = match (is_here, is_faded) {
        (true, _) => p.accent_text,
        (false, true) => p.faint,
        (false, false) => p.dim,
    };
    line(
        ui,
        glyph,
        symbol,
        FontId::proportional(16.0),
        color,
        Align::Center,
    );
    let mut text = row.with_min_x(row.left() + 27.0);
    text.max.x -= 24.0 * buttons as f32;
    let color = match (is_here, is_faded) {
        (true, _) => p.accent_text,
        (false, true) => p.dim,
        (false, false) => p.text,
    };
    line(
        ui,
        text,
        label,
        FontId::proportional(13.0),
        color,
        Align::Min,
    );
    (response, row)
}

/// Whether the active pane shows this folder.
fn is_here(shared: &Shared, path: &VPath) -> bool {
    shared.here == local(path.clone())
}

fn folder(
    ui: &mut Ui,
    symbol: &str,
    label: &str,
    path: &VPath,
    shared: &Shared,
    acts: &mut Vec<Act>,
) -> Response {
    let is_here = is_here(shared, path);
    let (response, _) = item(ui, symbol, label, ROW, is_here, false, 0);
    open_on_click(&response, path, acts);
    response
}

fn open_on_click(response: &Response, path: &VPath, acts: &mut Vec<Act>) {
    if response.clicked() {
        acts.push(Act::GoHere(local(path.clone())));
    }
    if response.middle_clicked() {
        acts.push(Act::NewTabHere(local(path.clone())));
    }
    if let Some(dragged) = response.dnd_release_payload::<Dragged>() {
        acts.push(Act::Dropped(dragged.side, local(path.clone())));
    }
}

/// What to call a drive.
pub fn drive_name(drive: &Drive) -> String {
    let volume = &drive.volume;
    let is_letter = volume.device.len() == 2 && volume.device.ends_with(':');
    let name = if !volume.label.is_empty() {
        volume.label.clone()
    } else if drive.path.as_ref().is_some_and(VPath::is_root) {
        t().file_system.to_owned()
    } else if volume.size > 0 {
        fill(t().size_volume, &[&format::size(volume.size)])
    } else {
        volume.device.clone()
    };
    if is_letter && name != volume.device {
        format!("{name} ({})", volume.device)
    } else {
        name
    }
}

fn show_drive(ui: &mut Ui, drive: &Drive, shared: &Shared, acts: &mut Vec<Act>) {
    let volume = &drive.volume;
    let is_locked = volume.protection == Protection::Locked;
    let symbol = match volume.kind {
        _ if is_locked => icon::LOCK_SIMPLE,
        Kind::Fixed => icon::HARD_DRIVE,
        Kind::Removable => icon::USB,
        Kind::Optical => icon::DISC,
        Kind::Network => icon::SHARE_NETWORK,
    };
    let name = drive_name(drive);
    let is_mounted = drive.path.is_some();
    let is_busy = shared.drives.is_busy(&volume.id);
    let is_here = drive.path.as_ref().is_some_and(|path| {
        shared
            .drives
            .holding(&shared.here.path)
            .is_some_and(|d| d.path.as_ref() == Some(path))
            && shared.here.fs.caps().has(ferro_vfs::Caps::LOCAL)
    });
    let height = if drive.space.is_some() { 38.0 } else { ROW };
    let buttons = usize::from(volume.can_eject || is_busy) + usize::from(volume.can_unmount);
    let (response, row) = item(ui, symbol, &name, height, is_here, !is_mounted, buttons);
    if let Some(space) = drive.space.filter(|space| space.total > 0) {
        let bar = Rect::from_min_max(
            egui::pos2(row.left() + 27.0, row.bottom()),
            egui::pos2(row.right(), row.bottom() + 3.0),
        );
        gauge(ui, bar, 1.0 - space.free as f32 / space.total as f32);
    }

    let mut right = row.right() + 4.0;
    let mut button = |ui: &mut Ui, wish: Wish, symbol, title: &str| {
        let place =
            Rect::from_min_size(egui::pos2(right - 24.0, row.top() + 2.0), Vec2::splat(24.0));
        right -= 24.0;
        let mut ui = ui.new_child(UiBuilder::new().max_rect(place).id_salt(title));
        // The name of the drive tells people who cannot see it which one it is.
        let label = format!("{title} {name}");
        if icon_button(&mut ui, symbol, &label, 24.0).clicked() {
            acts.push(Act::Drive(drive.clone(), wish));
        }
    };
    if is_busy {
        let center = egui::pos2(right - 12.0, row.center().y);
        let place = Rect::from_center_size(center, Vec2::splat(14.0));
        ui.put(place, egui::Spinner::new().size(14.0));
    } else {
        if volume.can_eject {
            button(ui, Wish::Eject, icon::EJECT, t().eject);
        }
        if volume.can_unmount {
            let (symbol, title) = match volume.protection {
                Protection::None => (icon::MINUS_CIRCLE, t().unmount),
                _ => (icon::LOCK_SIMPLE, t().lock),
            };
            button(ui, Wish::Unmount, symbol, title);
        }
    }

    match &drive.path {
        Some(path) => open_on_click(&response, path, acts),
        None if is_locked && response.clicked() => {
            acts.push(Act::AskUnlock(drive.clone()));
        }
        None if volume.can_mount && response.clicked() => {
            acts.push(Act::Drive(drive.clone(), Wish::Open));
        }
        None => {}
    }
    response.context_menu(|ui| {
        let mut wish = |ui: &mut Ui, wish, text: &str| {
            if ui.button(text).clicked() {
                acts.push(match wish {
                    Wish::Unlock => Act::AskUnlock(drive.clone()),
                    _ => Act::Drive(drive.clone(), wish),
                });
            }
        };
        if is_locked {
            wish(ui, Wish::Unlock, t().unlock);
        }
        if volume.can_mount {
            wish(ui, Wish::Open, t().mount);
        }
        if volume.can_unmount {
            let text = match volume.protection {
                Protection::None => t().unmount,
                _ => t().lock,
            };
            wish(ui, Wish::Unmount, text);
        }
        if volume.can_eject {
            wish(ui, Wish::Eject, t().eject);
        }
    });
    let mut facts = vec![volume.device.clone(), volume.file_system.clone()];
    if volume.size > 0 {
        facts.push(format::size(volume.size));
    }
    if let Some(path) = &drive.path {
        facts.push(ferro_vfs::LocalFs::show(path));
    }
    facts.retain(|fact| !fact.is_empty());
    response.on_hover_text(facts.join("\n"));
}
