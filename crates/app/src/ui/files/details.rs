//! The list with one item per row and a column for each detail.

use super::icons::file_icon;
use crate::{
    app::Act,
    format,
    grid::{Flow, Grid},
    i18n::t,
    settings::Settings,
    tab::{Row, Tab},
    theme::{self, palette},
    ui::line,
};
use egui::{Align, FontId, Id, Rect, Sense, Stroke, Ui, Vec2, WidgetInfo, WidgetType, vec2};
use egui_phosphor::regular as icon;
use ferro_core::sort::Column;

const PADDING: f32 = 10.0;

struct Columns {
    name: Rect,
    extension: Option<Rect>,
    size: Rect,
    modified: Option<Rect>,
}

/// Divides a row. Narrow panes show less.
fn columns(row: Rect) -> Columns {
    let mut right = row.right() - PADDING;
    let mut take = |width: f32| {
        let area = Rect::from_x_y_ranges(right - width..=right, row.y_range());
        right -= width + 14.0;
        area
    };
    let modified = (row.width() > 380.0).then(|| take(112.0));
    let size = take(68.0);
    let extension = (row.width() > 520.0).then(|| take(56.0));
    Columns {
        name: Rect::from_x_y_ranges(row.left() + PADDING..=right, row.y_range()),
        extension,
        size,
        modified,
    }
}

pub fn header(ui: &mut Ui, side: usize, tab: &Tab, acts: &mut Vec<Act>) {
    let (area, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), Sense::hover());
    let p = palette(ui);
    let columns = columns(area);
    let mut cell = |area: Option<Rect>, column, title: &str, align| {
        let Some(area) = area else { return };
        let response = ui.interact(area, Id::new(("header", side, title)), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, title));
        let is_sorted = tab.sort.0 == column;
        let color = if is_sorted || response.hovered() {
            p.text
        } else {
            p.faint
        };
        let font = theme::medium(12.0);
        let arrow = match tab.sort {
            (sorted, _) if sorted != column => String::new(),
            (_, true) => format!(" {}", icon::CARET_DOWN),
            (_, false) => format!(" {}", icon::CARET_UP),
        };
        line(ui, area, &(title.to_owned() + &arrow), font, color, align);
        if response.clicked() {
            acts.push(Act::Sort(side, column));
        }
    };
    let name = columns.name.with_min_x(columns.name.left() + 26.0);
    cell(Some(name), Column::Name, t().col_name, Align::Min);
    cell(
        columns.extension,
        Column::Extension,
        t().col_extension,
        Align::Min,
    );
    cell(Some(columns.size), Column::Size, t().col_size, Align::Max);
    cell(
        columns.modified,
        Column::Modified,
        t().col_modified,
        Align::Max,
    );
    let line = Stroke::new(1.0_f32, p.border);
    ui.painter().hline(area.x_range(), area.bottom(), line);
}

pub fn grid(area: Rect, settings: &Settings) -> Grid {
    let height = if settings.compact { 22.0 } else { 27.0 };
    Grid::new(Flow::Down, area.size(), vec2(area.width(), height))
}

pub fn draw(ui: &Ui, area: Rect, tab: &Tab, row: Row, is_marked: bool) {
    let p = palette(ui);
    let columns = columns(area);
    let icon_area = Rect::from_min_size(columns.name.min, Vec2::new(18.0, area.height()));
    let name_area = columns.name.with_min_x(columns.name.left() + 26.0);
    let font = FontId::proportional(13.5);
    match row {
        Row::Parent => {
            let glyph = FontId::proportional(16.0);
            line(
                ui,
                icon_area,
                icon::ARROW_BEND_LEFT_UP,
                glyph,
                p.dim,
                Align::Center,
            );
            line(ui, name_area, "..", font, p.dim, Align::Min);
        }
        Row::Entry(entry) => {
            let faded = file_icon(ui, icon_area, entry);
            let (color, font) = if is_marked {
                (p.accent_text, theme::medium(13.5))
            } else {
                (p.text.gamma_multiply(faded), font)
            };
            let place = line(ui, name_area, &format::name(entry), font, color, Align::Min);
            if let Some(target) = &entry.link_target {
                let rest = name_area.with_min_x(place.right() + 6.0);
                if rest.width() > 40.0 {
                    let text = format!("{} {target}", icon::ARROW_RIGHT);
                    line(
                        ui,
                        rest,
                        &text,
                        FontId::proportional(12.0),
                        p.faint,
                        Align::Min,
                    );
                }
            }
            let small = FontId::proportional(12.5);
            if let Some(area) = columns.extension {
                let extension = ferro_vfs::names::display(entry.split_name().1).to_lowercase();
                line(ui, area, &extension, small.clone(), p.faint, Align::Min);
            }
            match tab.size_of(entry) {
                Some(size) => {
                    let text = format::size(size);
                    line(ui, columns.size, &text, small.clone(), p.dim, Align::Max);
                }
                None => {
                    line(ui, columns.size, "—", small.clone(), p.faint, Align::Max);
                }
            }
            if let (Some(area), Some(time)) = (columns.modified, entry.modified) {
                line(ui, area, &format::time(time), small, p.dim, Align::Max);
            }
        }
    }
}
