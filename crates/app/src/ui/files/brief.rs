//! Only the names, in as many columns as fit.

use super::{CLOUD, ICON, PADDING, name, row_height};
use crate::{
    format,
    grid::{Flow, Grid},
    settings::Settings,
    tab::{Row, Tab},
    theme,
    ui::text_width,
};
use egui::{Rect, Ui, vec2};

/// Room for the bar that scrolls, below the last row.
const BAR: f32 = 8.0;

pub fn grid(ui: &Ui, area: Rect, tab: &Tab, settings: &Settings) -> Grid {
    // Marked names are a bit wider, and nothing should move when they are.
    let widths = tab.widest().map(|entry| {
        let sign = if entry.online_only { CLOUD } else { 0.0 };
        text_width(ui, &format::name(entry), theme::medium(13.5)) + sign
    });
    let longest = widths.fold(0.0, f32::max);
    let width = column_width(longest + ICON + 2.0 * PADDING, area.width());
    let room = vec2(area.width(), area.height() - BAR);
    Grid::new(Flow::Right, room, vec2(width, row_height(settings)))
}

/// Columns are equally wide and fill the area. One long name must not leave
/// only a single column, so such names are cut.
fn column_width(needed: f32, area: f32) -> f32 {
    const SMALLEST: f32 = 110.0;
    const LONG: f32 = 260.0;
    let needed = needed.clamp(SMALLEST, LONG.max(area / 2.0));
    area / (area / needed).floor().max(1.0)
}

/// Where the name of an item is, with some room for a longer one.
pub fn name_place(cell: Rect, end: f32) -> Rect {
    let left = cell.left() + PADDING + ICON - 5.0;
    let right = (left + 220.0).min(end).max(cell.right() - PADDING);
    Rect::from_x_y_ranges(left..=right, cell.y_range())
}

/// Returns whether the name is cut.
pub fn draw(ui: &Ui, area: Rect, tab: &Tab, row: Row, is_marked: bool) -> bool {
    name(ui, area.shrink2(vec2(PADDING, 0.0)), tab, row, is_marked).1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_fill_the_area() {
        // Short names, names that need the room, and one that is too long
        assert_eq!(column_width(20.0, 480.0), 120.0);
        assert_eq!(column_width(200.0, 480.0), 240.0);
        assert_eq!(column_width(161.0, 480.0), 240.0);
        assert_eq!(column_width(160.0, 480.0), 160.0);
        assert_eq!(column_width(900.0, 480.0), 480.0);
        assert_eq!(column_width(900.0, 800.0), 400.0);
        // There is always one column, even in tiny areas.
        assert_eq!(column_width(200.0, 90.0), 90.0);
    }
}
