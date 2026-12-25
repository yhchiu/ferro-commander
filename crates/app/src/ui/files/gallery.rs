//! Pictures of the files with their names below.

use super::icons::large_icon;
use crate::{
    format,
    grid::{Flow, Grid},
    i18n::t,
    settings::{Settings, ThumbnailSize},
    tab::{Row, Tab},
    theme::{self, palette},
    thumbnails::{Thumbnail, Thumbnails},
    ui::line,
};
use egui::{
    Align, Color32, FontId, Id, Rect, Ui, Vec2,
    epaint::RectShape,
    pos2,
    text::{LayoutJob, TextFormat, TextWrapping},
    vec2,
};
use egui_phosphor::regular as icon;

/// Between a picture and the edge of its cell.
const PADDING: f32 = 10.0;
/// Two lines of text and the gap above them.
const NAME: f32 = 42.0;

pub fn grid(area: Rect, settings: &Settings) -> Grid {
    let size = settings.thumbnail_size.points();
    let width = cell_width(size + 2.0 * PADDING, area.width());
    let cell = vec2(width, size + PADDING + NAME + 6.0);
    Grid::new(Flow::Down, area.size(), cell)
}

/// As many cells as fit share the whole width.
fn cell_width(needed: f32, area: f32) -> f32 {
    area / (area / needed).floor().max(1.0)
}

/// Larger or smaller pictures with Ctrl and the wheel. Returns the new size.
pub fn turned(ui: &Ui, area: Rect, size: ThumbnailSize) -> Option<ThumbnailSize> {
    if !ui.rect_contains_pointer(area) {
        return None;
    }
    let turned = ui.input(|input| input.zoom_delta()).ln();
    let id = Id::new("thumbnail-wheel");
    // One notch of a wheel comes in several parts.
    let sum = ui.data(|data| data.get_temp(id)).unwrap_or(0.0) + turned;
    let is_step = sum.abs() > 0.15;
    ui.data_mut(|data| data.insert_temp(id, if is_step { 0.0 } else { sum }));
    is_step.then(|| size.step(sum > 0.0))
}

/// Where the name of an item is.
pub fn name_place(cell: Rect, settings: &Settings) -> Rect {
    let top = cell.top() + PADDING + settings.thumbnail_size.points() + 6.0;
    let place = Rect::from_x_y_ranges(cell.x_range(), top..=cell.bottom() - 6.0);
    place.shrink2(vec2(PADDING, 0.0))
}

/// Returns whether the name is cut.
pub fn draw(
    ui: &Ui,
    area: Rect,
    tab: &Tab,
    row: Row,
    is_marked: bool,
    thumbnails: &mut Thumbnails,
    settings: &Settings,
) -> bool {
    let p = palette(ui);
    let size = settings.thumbnail_size.points();
    let place = Rect::from_center_size(
        pos2(area.center().x, area.top() + PADDING + size / 2.0),
        Vec2::splat(size),
    );
    let below = name_place(area, settings);
    let entry = match row {
        Row::Parent => {
            let font = FontId::proportional(icon_size(size));
            let up = icon::ARROW_BEND_LEFT_UP;
            line(ui, place, up, font, p.dim, Align::Center);
            return name(ui, below, t().parent_row, p.dim, false);
        }
        Row::Entry(entry) => entry,
    };
    let scale = ui.ctx().pixels_per_point();
    let faded = if entry.hidden { 0.65 } else { 1.0 };
    match thumbnails.get(&tab.holder(entry), entry, size * scale, settings) {
        Thumbnail::Picture(texture) => {
            let natural = texture.size_vec2() / scale;
            let room = place.size() / natural;
            // Small pictures stay as they are.
            let shown = natural * room.min_elem().min(1.0);
            let shown = Rect::from_center_size(place.center(), shown);
            // What is transparent would be dark with the dark theme, as many drawings are.
            let paper = Color32::from_gray(0xd8).gamma_multiply(faded);
            ui.painter().rect_filled(shown.shrink(0.5), 4.0, paper);
            let white = Color32::WHITE.gamma_multiply(faded);
            let shape = RectShape::filled(shown, 4.0, white);
            let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            ui.painter().add(shape.with_texture(texture.id(), whole));
        }
        Thumbnail::Waiting | Thumbnail::None => {
            large_icon(ui, place, entry, icon_size(size));
        }
    }
    if entry.online_only {
        let corner = Rect::from_center_size(place.right_top() + vec2(-9.0, 9.0), Vec2::splat(20.0));
        ui.painter().circle_filled(corner.center(), 10.0, p.surface);
        let font = FontId::proportional(14.0);
        line(ui, corner, icon::CLOUD, font, p.dim, Align::Center);
    }
    let color = if is_marked {
        p.accent_text
    } else {
        p.text.gamma_multiply(faded)
    };
    name(ui, below, &format::name(entry), color, is_marked)
}

fn icon_size(size: f32) -> f32 {
    (size * 0.55).min(72.0)
}

/// Writes a name in two lines at most. Returns whether it is cut.
fn name(ui: &Ui, area: Rect, text: &str, color: Color32, is_marked: bool) -> bool {
    let font = if is_marked {
        theme::medium(12.5)
    } else {
        FontId::proportional(12.5)
    };
    let mut job = LayoutJob::single_section(text.to_owned(), TextFormat::simple(font, color));
    job.halign = Align::Center;
    job.wrap = TextWrapping {
        max_width: area.width(),
        max_rows: 2,
        ..Default::default()
    };
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let is_cut = galley.elided;
    ui.painter().galley(area.center_top(), galley, color);
    is_cut
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_share_the_width() {
        assert_eq!(cell_width(148.0, 480.0), 160.0);
        assert_eq!(cell_width(148.0, 148.0), 148.0);
        assert_eq!(cell_width(148.0, 100.0), 100.0);
    }

    #[test]
    fn sizes_have_ends() {
        use ThumbnailSize::{Huge, Large, Medium, Small};
        let larger = [Small, Medium, Large, Huge].map(|size| size.step(true));
        assert_eq!(larger, [Medium, Large, Huge, Huge]);
        let smaller = [Small, Medium, Large, Huge].map(|size| size.step(false));
        assert_eq!(smaller, [Small, Small, Medium, Large]);
    }
}
