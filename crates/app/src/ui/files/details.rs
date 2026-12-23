//! The list with one item per row and a column for each detail.

use super::{ICON, PADDING, name, row_height, title};
use crate::{
    app::Act,
    format,
    grid::{Flow, Grid},
    settings::Settings,
    tab::{Row, Tab},
    theme::palette,
    ui::{line, line_or_cut},
};
use egui::{Align, FontId, Rect, Ui, vec2};
use egui_phosphor::regular as icon;
use ferro_core::sort::{Column, Listed};

struct Columns {
    name: Rect,
    folder: Option<Rect>,
    extension: Option<Rect>,
    size: Rect,
    modified: Option<Rect>,
}

/// Divides a row. Narrow panes show less. In mixed lists, the folder of an item
/// is more important than its extension.
fn columns(row: Rect, is_mixed: bool) -> Columns {
    let mut right = row.right() - PADDING;
    let mut take = |width: f32| {
        let area = Rect::from_x_y_ranges(right - width..=right, row.y_range());
        right -= width + 14.0;
        area
    };
    let modified = (row.width() > 380.0).then(|| take(112.0));
    let size = take(68.0);
    let extension = (row.width() > 520.0 && !is_mixed).then(|| take(56.0));
    let rest = Rect::from_x_y_ranges(row.left() + PADDING..=right, row.y_range());
    let (name, folder) = if is_mixed && rest.width() > 160.0 {
        let (name, folder) = rest.split_left_right_at_fraction(0.55);
        (name.with_max_x(name.right() - 14.0), Some(folder))
    } else {
        (rest, None)
    };
    Columns {
        name,
        folder,
        extension,
        size,
        modified,
    }
}

pub fn header(ui: &mut Ui, area: Rect, side: usize, tab: &Tab, acts: &mut Vec<Act>) {
    let columns = columns(area, tab.is_mixed());
    let name = columns.name.with_min_x(columns.name.left() + ICON);
    let titles = [
        (Some(name), Column::Name, Align::Min),
        (columns.folder, Column::Folder, Align::Min),
        (columns.extension, Column::Extension, Align::Min),
        (Some(columns.size), Column::Size, Align::Max),
        (columns.modified, Column::Modified, Align::Max),
    ];
    for (area, column, align) in titles {
        if let Some(area) = area {
            title(ui, area, side, tab, column, align, acts);
        }
    }
}

pub fn grid(area: Rect, settings: &Settings) -> Grid {
    let cell = vec2(area.width(), row_height(settings));
    Grid::new(Flow::Down, area.size(), cell)
}

/// Where the name of an item is.
pub fn name_place(row: Rect, tab: &Tab) -> Rect {
    let name = columns(row, tab.is_mixed()).name;
    name.with_min_x(name.left() + ICON - 5.0)
}

/// Returns whether the name is cut.
pub fn draw(ui: &Ui, area: Rect, tab: &Tab, row: Row, is_marked: bool) -> bool {
    let p = palette(ui);
    let columns = columns(area, tab.is_mixed());
    let (place, mut is_cut) = name(ui, columns.name, row, is_marked);
    let Row::Entry(entry) = row else {
        return is_cut;
    };
    if let Some(target) = &entry.link_target {
        let rest = columns.name.with_min_x(place.right() + 6.0);
        if rest.width() > 40.0 {
            let text = format!("{} {target}", icon::ARROW_RIGHT);
            let font = FontId::proportional(12.0);
            line(ui, rest, &text, font, p.faint, Align::Min);
        }
    }
    let small = FontId::proportional(12.5);
    if let Some(area) = columns.folder {
        let folder = ferro_vfs::names::display(entry.folder());
        is_cut |= line_or_cut(ui, area, &folder, small.clone(), p.dim, Align::Min).1;
    }
    if let Some(area) = columns.extension {
        let extension = ferro_vfs::names::display(entry.split_name().1).to_lowercase();
        line(ui, area, &extension, small.clone(), p.faint, Align::Min);
    }
    let (size, color) = match tab.size_of(entry) {
        Some(size) => (format::size(size), p.dim),
        None => ("—".to_owned(), p.faint),
    };
    line(ui, columns.size, &size, small.clone(), color, Align::Max);
    if let (Some(area), Some(time)) = (columns.modified, entry.modified) {
        line(ui, area, &format::time(time), small, p.dim, Align::Max);
    }
    is_cut
}
