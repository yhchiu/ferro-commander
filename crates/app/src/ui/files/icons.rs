//! Icons that show what kind of file something is.

use crate::{
    icons,
    theme::{self, Palette, palette},
    ui::line,
};
use egui::{Align, Color32, FontId, Rect, TextureHandle, Ui, Vec2, pos2};
use egui_phosphor::{fill as solid, regular as icon};
use ferro_core::Location;
use ferro_vfs::{Entry, Kind};

/// Draws the icon of an entry. Returns how visible its name should be. `place` tells where
/// the entry is, if it is still there.
pub fn file_icon(
    ui: &Ui,
    area: Rect,
    entry: &Entry,
    place: impl FnOnce() -> Option<Location>,
) -> f32 {
    large_icon(ui, area, entry, 17.0, place)
}

/// The same in any size.
pub fn large_icon(
    ui: &Ui,
    area: Rect,
    entry: &Entry,
    size: f32,
    place: impl FnOnce() -> Option<Location>,
) -> f32 {
    let p = palette(ui);
    let faded = if entry.hidden { 0.65 } else { 1.0 };
    // Letters leave some space around them, pictures do not.
    let pixels = (size / 17.0 * 16.0 * ui.pixels_per_point()).round();
    let style = icons::Style {
        pixels: pixels as u32,
        text: p.text,
    };
    match icons::get(ui.ctx(), entry, style, place) {
        Some(texture) => picture(ui, area, &texture, pixels, faded),
        None => {
            let (glyph, color, is_solid) = entry_icon(entry, p);
            let font = if is_solid {
                theme::filled(size)
            } else {
                FontId::proportional(size)
            };
            let color = color.gamma_multiply(faded);
            line(ui, area, glyph, font, color, Align::Center);
        }
    }
    if entry.kind.is_link() {
        let scale = size / 17.0;
        let center = area.center() + Vec2::new(6.0, 5.0) * scale;
        let corner = Rect::from_center_size(center, Vec2::splat(10.0 * scale));
        ui.painter().circle_filled(center, 5.0 * scale, p.surface);
        let font = FontId::proportional(9.0 * scale);
        let arrow = icon::ARROW_BEND_UP_RIGHT;
        line(ui, corner, arrow, font, p.text, Align::Center);
    }
    faded
}

/// Draws an icon of the system in the middle, sharp if it has the right size.
fn picture(ui: &Ui, area: Rect, texture: &TextureHandle, pixels: f32, faded: f32) {
    let natural = texture.size_vec2();
    let size = natural * (pixels / natural.max_elem()).min(1.0);
    let scale = ui.pixels_per_point();
    let start = area.center().to_vec2() * scale - size / 2.0;
    let start = pos2(start.x.round(), start.y.round()) / scale;
    let place = Rect::from_min_size(start, size / scale);
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    let color = Color32::WHITE.gamma_multiply(faded);
    ui.painter().image(texture.id(), place, whole, color);
}

/// Icon, colour, and whether the icon is a filled one.
fn entry_icon(entry: &Entry, p: &Palette) -> (&'static str, Color32, bool) {
    match entry.kind {
        Kind::Dir | Kind::LinkToDir => return (solid::FOLDER_SIMPLE, p.folder, true),
        Kind::Other => return (icon::GEAR, p.faint, false),
        Kind::File | Kind::LinkToFile => {}
    }
    // Colours that work on light and dark.
    const VIOLET: Color32 = Color32::from_rgb(0x9A, 0x7B, 0xE0);
    const PINK: Color32 = Color32::from_rgb(0xD9, 0x6F, 0xA6);
    const TEAL: Color32 = Color32::from_rgb(0x2F, 0xA8, 0x93);
    const BLUE: Color32 = Color32::from_rgb(0x4F, 0x8F, 0xE0);
    const RED: Color32 = Color32::from_rgb(0xDC, 0x5B, 0x5B);
    const GREEN: Color32 = Color32::from_rgb(0x46, 0xA8, 0x6B);
    const AMBER: Color32 = Color32::from_rgb(0xC9, 0x95, 0x3A);
    let extension = entry.split_name().1.to_ascii_lowercase();
    let (glyph, color) = match extension.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "svg" | "ico" | "tif" | "tiff"
        | "heic" | "avif" | "psd" | "xcf" => (icon::FILE_IMAGE, VIOLET),
        "mp3" | "flac" | "wav" | "ogg" | "opus" | "m4a" | "aac" | "wma" => (icon::FILE_AUDIO, PINK),
        "mp4" | "mkv" | "avi" | "mov" | "webm" | "wmv" | "mpg" | "mpeg" => (icon::FILE_VIDEO, PINK),
        "zip" | "7z" | "rar" | "tar" | "gz" | "xz" | "bz2" | "zst" | "tgz" | "txz" | "deb"
        | "rpm" | "cab" => (icon::FILE_ZIP, AMBER),
        "iso" | "img" | "vhd" | "vmdk" | "qcow2" => (icon::DISC, AMBER),
        "pdf" => (icon::FILE_PDF, RED),
        "doc" | "docx" | "odt" | "rtf" => (icon::FILE_DOC, BLUE),
        "xls" | "xlsx" | "ods" | "csv" => (icon::FILE_XLS, GREEN),
        "ppt" | "pptx" | "odp" => (icon::FILE_PPT, RED),
        "rs" | "c" | "h" | "cpp" | "hpp" | "cs" | "go" | "java" | "kt" | "py" | "rb" | "php"
        | "js" | "ts" | "jsx" | "tsx" | "vue" | "swift" | "pas" | "lua" | "pl" | "html" | "css"
        | "scss" | "xml" | "json" | "toml" | "yaml" | "yml" | "sql" => (icon::FILE_CODE, TEAL),
        "sh" | "bash" | "bat" | "cmd" | "ps1" => (icon::TERMINAL_WINDOW, TEAL),
        "exe" | "msi" | "appimage" | "run" => (icon::APP_WINDOW, GREEN),
        "txt" | "md" | "log" | "ini" | "cfg" | "conf" | "srt" => (icon::FILE_TEXT, p.dim),
        _ => (icon::FILE, p.dim),
    };
    (glyph, color, false)
}
