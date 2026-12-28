//! The list with one item per row and a column for each detail.

use super::{ICON, PADDING, name, row_height, title};
use crate::{
    app::Act,
    columns::{self, ALWAYS, Columns, Field, Place, Width, Widths},
    format,
    grid::{Flow, Grid},
    settings::Settings,
    tab::{Row, Tab},
    theme::palette,
    ui::{line, line_or_cut},
};
use egui::{Align, CursorIcon, FontId, Id, PointerButton, Rangef, Rect, Sense, Stroke, Ui, vec2};
use egui_phosphor::regular as icon;
use ferro_core::sort::{Column, Listed};

const FOLDER: Field = Field {
    column: Column::Folder,
    align: Align::Min,
    usual: Width::Share(0.45),
    smallest: 60.0,
    leaves: 86.0,
};
const EXTENSION: Field = Field {
    column: Column::Extension,
    align: Align::Min,
    usual: Width::Points(56.0),
    smallest: 36.0,
    leaves: 222.0,
};
const SIZE: Field = Field {
    column: Column::Size,
    align: Align::Max,
    usual: Width::Points(68.0),
    smallest: 44.0,
    leaves: ALWAYS,
};
const MODIFIED: Field = Field {
    column: Column::Modified,
    align: Align::Max,
    usual: Width::Points(112.0),
    smallest: 44.0,
    leaves: 152.0,
};

static USUAL: [Field; 3] = [EXTENSION, SIZE, MODIFIED];
/// In mixed lists, the folder of an item is more important than its extension.
static MIXED: [Field; 3] = [FOLDER, SIZE, MODIFIED];

/// Divides all rows of the list.
pub fn columns(area: Rect, tab: &Tab, widths: &Widths) -> Columns {
    let fields = if tab.is_mixed() { &MIXED } else { &USUAL };
    let row = Rangef::new(area.left() + PADDING, area.right() - PADDING);
    columns::divide(row, fields.iter(), widths)
}

pub fn header(
    ui: &mut Ui,
    area: Rect,
    side: usize,
    tab: &Tab,
    widths: &mut Widths,
    acts: &mut Vec<Act>,
) {
    let columns = columns(area, tab, widths);
    let name = Rect::from_x_y_ranges(columns.name, area.y_range());
    let name = name.with_min_x(name.left() + ICON);
    title(ui, name, side, tab, Column::Name, Align::Min, acts);
    for place in &columns.others {
        let Field { column, align, .. } = *place.field;
        let area = Rect::from_x_y_ranges(place.range, area.y_range());
        title(ui, area, side, tab, column, align, acts);
        handle(ui, area, side, place, widths);
    }
}

/// The line in front of a column, which changes its width.
fn handle(ui: &Ui, title: Rect, side: usize, place: &Place, widths: &mut Widths) {
    let column = place.field.column;
    let area = title.with_max_x(title.left());
    let area = area.with_min_x(title.left() - columns::GAP);
    let response = ui.interact(
        area,
        Id::new(("width", side, column)),
        Sense::click_and_drag(),
    );
    let response = response.on_hover_and_drag_cursor(CursorIcon::ResizeColumn);
    if response.double_clicked() {
        widths.reset(column);
    } else if response.dragged_by(PointerButton::Primary)
        && let Some(pointer) = response.interact_pointer_pos()
    {
        widths.drag(place, pointer.x);
    }
    let p = palette(ui);
    let color = if response.hovered() || response.dragged() {
        p.accent
    } else {
        p.border
    };
    let line = area.shrink2(vec2(0.0, 6.0));
    ui.painter()
        .vline(line.center().x, line.y_range(), Stroke::new(1.0_f32, color));
}

pub fn grid(area: Rect, settings: &Settings) -> Grid {
    let cell = vec2(area.width(), row_height(settings));
    Grid::new(Flow::Down, area.size(), cell)
}

/// Where the name of an item is.
pub fn name_place(row: Rect, columns: &Columns) -> Rect {
    let name = Rect::from_x_y_ranges(columns.name, row.y_range());
    name.with_min_x(name.left() + ICON - 5.0)
}

/// Returns whether the name is cut.
pub fn draw(ui: &Ui, area: Rect, tab: &Tab, columns: &Columns, row: Row, is_marked: bool) -> bool {
    let p = palette(ui);
    let name_area = Rect::from_x_y_ranges(columns.name, area.y_range());
    let (name, mut is_cut) = name(ui, name_area, tab, row, is_marked);
    let Row::Entry(entry) = row else {
        return is_cut;
    };
    if let Some(target) = &entry.link_target {
        let rest = name_area.with_min_x(name.right() + 6.0);
        if rest.width() > 40.0 {
            let text = format!("{} {target}", icon::ARROW_RIGHT);
            let font = FontId::proportional(12.0);
            line(ui, rest, &text, font, p.faint, Align::Min);
        }
    }
    for place in &columns.others {
        let area = Rect::from_x_y_ranges(place.range, area.y_range());
        let (text, color) = match place.field.column {
            // Has a place of its own.
            Column::Name => continue,
            Column::Folder => (ferro_vfs::names::display(entry.folder()).into(), p.dim),
            Column::Extension => {
                let extension = ferro_vfs::names::display(entry.split_name().1);
                (extension.to_lowercase(), p.faint)
            }
            Column::Size => match tab.size_of(entry) {
                Some(size) => (format::size(size), p.dim),
                None => ("—".to_owned(), p.faint),
            },
            Column::Modified => (entry.modified.map(format::time).unwrap_or_default(), p.dim),
        };
        let font = FontId::proportional(12.5);
        let (_, is_short) = line_or_cut(ui, area, &text, font, color, place.field.align);
        is_cut |= is_short && place.field.column == Column::Folder;
    }
    is_cut
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_panes_show_more() {
        let shown = |width: f32, fields: &'static [Field]| {
            let row = Rangef::new(PADDING, width - PADDING);
            let columns = columns::divide(row, fields.iter(), &Widths::default());
            let shown = columns.others.iter().map(|place| place.field.column);
            shown.collect::<Vec<_>>()
        };
        use Column::{Extension, Folder, Modified, Size};
        assert_eq!(shown(380.0, &USUAL), [Size]);
        assert_eq!(shown(381.0, &USUAL), [Size, Modified]);
        assert_eq!(shown(521.0, &USUAL), [Extension, Size, Modified]);
        assert_eq!(shown(250.0, &MIXED), [Size]);
        assert_eq!(shown(270.0, &MIXED), [Folder, Size]);
        assert_eq!(shown(400.0, &MIXED), [Folder, Size, Modified]);
    }
}
