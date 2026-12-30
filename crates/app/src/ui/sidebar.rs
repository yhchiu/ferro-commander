//! Places, drives and servers next to the panes.

use super::{
    icon_button, line,
    pane::gauge,
    spots::{self, Spot, Target},
};
use crate::{
    app::{Act, Shared},
    dragging::Dragged,
    drives::{Drive, Wish},
    favorites::{Favorite, Words},
    format,
    i18n::{fill, t},
    network::Site,
    pane::local,
    theme::{self, palette},
    visits::Visit,
};
use egui::{
    Align, CornerRadius, DragAndDrop, FontId, LayerId, Order, Rect, Response, ScrollArea, Sense,
    Stroke, Ui, UiBuilder, Vec2, WidgetInfo, WidgetType, vec2,
};
use egui_phosphor::regular as icon;
use ferro_vfs::VPath;
use ferro_volumes::{Protection, Volume};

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
        for group in spots::groups(shared) {
            heading(ui, group.title);
            let favorites = group.spots.iter().filter_map(|spot| match spot.target {
                Target::Favorite(index, ..) => Some(index),
                _ => None,
            });
            let favorites: Vec<_> = favorites.collect();
            if !favorites.is_empty() {
                drop_favorite(ui, &favorites, acts);
            }
            for spot in &group.spots {
                show_spot(ui, spot, shared, acts);
            }
        }
        ui.add_space(8.0);
    });
}

fn show_spot(ui: &mut Ui, spot: &Spot, shared: &Shared, acts: &mut Vec<Act>) {
    match &spot.target {
        Target::Place(place) => {
            let (response, _) = item(ui, spot, ROW, 0, shared, acts);
            open_elsewhere(&response, &place.path, acts);
        }
        Target::Trash | Target::NewConnection => {
            item(ui, spot, ROW, 0, shared, acts);
        }
        Target::Favorite(index, favorite, words) => {
            show_favorite(ui, spot, *index, favorite, words, shared, acts);
        }
        Target::Drive(drive) => show_drive(ui, spot, drive, shared, acts),
        Target::Site(site) => show_site(ui, spot, site, true, shared, acts),
        Target::Guest(site) => show_site(ui, spot, site, false, shared, acts),
    }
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
    spot: &Spot,
    index: usize,
    favorite: &Favorite,
    words: &Words,
    shared: &Shared,
    acts: &mut Vec<Act>,
) {
    let (response, _) = item(ui, spot, ROW, 0, shared, acts);
    let response = response.interact(Sense::drag());
    response.dnd_set_drag_payload(DraggedFavorite(index));
    if response.middle_clicked() && !words.is_offline {
        acts.push(Act::OpenFavorite(shared.active, favorite.clone(), true));
    }
    if let Some(folder) = favorite.location(shared.network)
        && let Some(dragged) = response.dnd_release_payload::<Dragged>()
    {
        acts.push(Act::Dropped(dragged, folder));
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
        response.on_hover_text(&words.address);
    }
}

/// A server, whether connected or not.
fn show_site(
    ui: &mut Ui,
    spot: &Spot,
    site: &Site,
    is_saved: bool,
    shared: &Shared,
    acts: &mut Vec<Act>,
) {
    let session = shared.network.session(site.id);
    let is_connected = session.is_some();
    let buttons = usize::from(is_connected);
    let (response, row) = item(ui, spot, ROW, buttons, shared, acts);
    if let Some(session) = session {
        let corner = egui::pos2(row.right() - 20.0, row.top() + 2.0);
        let place = Rect::from_min_size(corner, Vec2::splat(24.0));
        let mut ui = ui.new_child(UiBuilder::new().max_rect(place).id_salt(site.id));
        let label = format!("{} {}", t().disconnect, spot.name);
        if icon_button(&mut ui, icon::PLUGS, &label, 24.0).clicked() {
            acts.push(Act::Disconnect(site.id));
        }
        if response.middle_clicked() {
            acts.push(Act::NewTabHere(session.home()));
        }
        if let Some(dragged) = response.dnd_release_payload::<Dragged>() {
            acts.push(Act::Dropped(dragged, session.home()));
        }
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

/// A row with an icon, which a click opens. Returns the place right of the text for more.
fn item(
    ui: &mut Ui,
    spot: &Spot,
    height: f32,
    buttons: usize,
    shared: &Shared,
    acts: &mut Vec<Act>,
) -> (Response, Rect) {
    let (label, is_faded) = (&spot.name, spot.is_faded);
    let is_here = spot.is_at(&shared.here, shared);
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
        spot.icon,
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
    if response.clicked() {
        acts.extend(spot.open(shared.active, shared));
    }
    (response, row)
}

/// What else can be done with a row that leads to a folder.
fn open_elsewhere(response: &Response, path: &VPath, acts: &mut Vec<Act>) {
    if response.middle_clicked() {
        acts.push(Act::NewTabHere(local(path.clone())));
    }
    if let Some(dragged) = response.dnd_release_payload::<Dragged>() {
        acts.push(Act::Dropped(dragged, local(path.clone())));
    }
}

/// Whether the system gives this drive a letter instead of a folder.
pub fn has_letter(volume: &Volume) -> bool {
    volume.device.len() == 2 && volume.device.ends_with(':')
}

/// What to call a drive.
pub fn drive_name(drive: &Drive) -> String {
    let volume = &drive.volume;
    let name = if !volume.label.is_empty() {
        volume.label.clone()
    } else if drive.path.as_ref().is_some_and(VPath::is_root) {
        t().file_system.to_owned()
    } else if volume.size > 0 {
        fill(t().size_volume, &[&format::size(volume.size)])
    } else {
        volume.device.clone()
    };
    if has_letter(volume) && name != volume.device {
        format!("{name} ({})", volume.device)
    } else {
        name
    }
}

fn show_drive(ui: &mut Ui, spot: &Spot, drive: &Drive, shared: &Shared, acts: &mut Vec<Act>) {
    let volume = &drive.volume;
    let name = &spot.name;
    let is_locked = volume.protection == Protection::Locked;
    let is_busy = shared.drives.is_busy(&volume.id);
    let height = if drive.space.is_some() { 38.0 } else { ROW };
    let buttons = usize::from(volume.can_eject || is_busy) + usize::from(volume.can_unmount);
    let (response, row) = item(ui, spot, height, buttons, shared, acts);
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

    if let Some(path) = &drive.path {
        open_elsewhere(&response, path, acts);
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
