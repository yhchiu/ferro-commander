//! The list of files in a pane.

use super::{line, text_width};
use crate::{
    app::{Act, PaneMenu},
    format,
    i18n::{fill, t},
    settings::Settings,
    tab::{Row, Tab},
    theme::{self, Palette, palette},
};
use egui::{
    Align, Color32, CornerRadius, EventFilter, FontId, Id, Key, Modifiers, PointerButton, Rect,
    ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, WidgetType, pos2,
};
use egui_phosphor::{fill as solid, regular as icon};
use ferro_core::sort::Column;
use ferro_vfs::{Entry, Kind};

/// What is being dragged: the chosen items of this pane.
pub struct Dragged {
    pub side: usize,
}

/// The widget that has the keyboard while a pane is active.
pub fn list_id(side: usize) -> Id {
    Id::new(("files", side))
}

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

pub fn list(
    ui: &mut Ui,
    side: usize,
    tab: &mut Tab,
    is_active: bool,
    settings: &Settings,
    acts: &mut Vec<Act>,
) {
    let p = palette(ui);
    let area = ui.available_rect_before_wrap();
    let height = if settings.compact { 22.0 } else { 27.0 };
    let id = list_id(side);

    // Lies behind the rows and takes what they leave.
    let background = ui.interact(area, id, Sense::click());
    background.widget_info(|| {
        let title = [t().left_pane, t().right_pane][side];
        WidgetInfo::labeled(WidgetType::Other, true, title)
    });
    ui.memory_mut(|memory| {
        let filter = EventFilter {
            tab: true,
            horizontal_arrows: true,
            vertical_arrows: true,
            escape: true,
        };
        memory.set_focus_lock_filter(id, filter);
    });
    if background.clicked() || background.secondary_clicked() {
        acts.push(Act::Activate(side));
    }
    background.context_menu(|ui| folder_menu(ui, acts));

    if tab.row_count() == usize::from(!tab.location.path.is_root()) {
        let message = match (tab.is_loaded, tab.filter().is_empty()) {
            (false, _) => t().loading,
            (true, true) => t().empty_folder,
            (true, false) => t().nothing_matches,
        };
        let middle = Rect::from_center_size(area.center(), Vec2::new(area.width(), 20.0));
        line(
            ui,
            middle,
            message,
            FontId::proportional(13.5),
            p.faint,
            Align::Center,
        );
    }

    tab.page = ((area.height() / height) as usize).max(2) - 1;
    let count = tab.row_count();
    ScrollArea::vertical()
        .id_salt((side, "rows"))
        .auto_shrink(false)
        .show_viewport(ui, |ui, viewport| {
            ui.set_height(height * count as f32);
            let origin = ui.max_rect().min;
            let width = ui.max_rect().width();
            let row_area = |index: usize| {
                let min = pos2(origin.x, origin.y + height * index as f32);
                Rect::from_min_size(min, Vec2::new(width, height))
            };
            let first = (viewport.top() / height).floor().max(0.0) as usize;
            let last = ((viewport.bottom() / height).ceil().max(0.0) as usize).min(count);
            for index in first..last {
                row(ui, row_area(index), side, index, tab, is_active, acts);
            }
            if std::mem::take(&mut tab.reveal) {
                ui.scroll_to_rect(row_area(tab.cursor()), None);
            }
        });
    // Dropping between the rows means this folder.
    if let Some(dragged) = background.dnd_release_payload::<Dragged>() {
        acts.push(Act::Dropped(dragged.side, tab.location.clone()));
    }
}

fn row(
    ui: &mut Ui,
    area: Rect,
    side: usize,
    index: usize,
    tab: &mut Tab,
    is_active: bool,
    acts: &mut Vec<Act>,
) {
    let p = palette(ui);
    let is_cursor = index == tab.cursor();
    let Some(row) = tab.row(index) else { return };
    let (name, is_marked) = match row {
        Row::Parent => (t().parent_row.to_owned(), false),
        Row::Entry(entry) => (format::name(entry), tab.is_marked(&entry.name)),
    };
    let id = Id::new(("row", side, index));
    let response = ui.interact(area, id, Sense::click_and_drag());
    response
        .widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, true, is_marked, &name));

    // Background
    let shape = area.shrink2(Vec2::new(4.0, 0.5));
    let radius = CornerRadius::same(theme::RADIUS);
    let fill = match (is_marked, is_cursor && is_active) {
        (true, true) => Some(p.accent.gamma_multiply(0.32)),
        (true, false) => Some(p.accent.gamma_multiply(0.16)),
        (false, true) => Some(p.hover),
        (false, false) if response.hovered() => Some(p.hover.gamma_multiply(0.5)),
        _ => None,
    };
    if let Some(fill) = fill {
        ui.painter().rect_filled(shape, radius, fill);
    }
    if is_cursor {
        let color = if is_active { p.accent } else { p.border };
        let stroke = Stroke::new(1.0_f32, color);
        ui.painter()
            .rect_stroke(shape, radius, stroke, StrokeKind::Inside);
    }

    // Content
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
            let faded = if entry.hidden { 0.65 } else { 1.0 };
            let (glyph, color, is_solid) = entry_icon(entry, p);
            let glyph_font = if is_solid {
                theme::filled(17.0)
            } else {
                FontId::proportional(17.0)
            };
            let color = color.gamma_multiply(faded);
            line(ui, icon_area, glyph, glyph_font, color, Align::Center);
            if entry.kind.is_link() {
                let corner = Rect::from_center_size(
                    icon_area.center() + Vec2::new(6.0, 5.0),
                    Vec2::splat(10.0),
                );
                ui.painter().circle_filled(corner.center(), 5.0, p.surface);
                let glyph = FontId::proportional(9.0);
                line(
                    ui,
                    corner,
                    icon::ARROW_BEND_UP_RIGHT,
                    glyph,
                    p.text,
                    Align::Center,
                );
            }
            let (color, font) = if is_marked {
                (p.accent_text, theme::medium(13.5))
            } else {
                (p.text.gamma_multiply(faded), font)
            };
            let place = line(ui, name_area, &name, font, color, Align::Min);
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

    // Folders take what is dropped on them.
    let folder = match row {
        Row::Parent => tab.location.path.parent(),
        Row::Entry(entry) if entry.kind.is_dir_like() => Some(tab.location.path.child(&entry.name)),
        Row::Entry(_) => None,
    };
    let target = ferro_core::Location::new(
        tab.location.fs.clone(),
        folder.clone().unwrap_or_else(|| tab.location.path.clone()),
    );
    if response.dnd_hover_payload::<Dragged>().is_some() && folder.is_some() {
        let stroke = Stroke::new(2.0_f32, p.accent);
        ui.painter()
            .rect_stroke(shape, radius, stroke, StrokeKind::Inside);
    }
    if let Some(dragged) = response.dnd_release_payload::<Dragged>() {
        acts.push(Act::Dropped(dragged.side, target.clone()));
    }

    // Mouse
    let modifiers = ui.input(|input| input.modifiers);
    if response.drag_started_by(PointerButton::Primary) && row != Row::Parent {
        acts.push(Act::Activate(side));
        tab.set_cursor(index);
        response.dnd_set_drag_payload(Dragged { side });
    }
    if response.dragged() && response.dnd_hover_payload::<Dragged>().is_none() {
        drag_hint(ui, tab);
    }
    if response.clicked() {
        click(tab, index, modifiers);
        acts.push(Act::Activate(side));
    }
    if response.double_clicked() {
        acts.push(Act::Activate(side));
        acts.push(Act::Run(crate::keys::Command::Open));
    }
    if response.middle_clicked() && folder.is_some() {
        acts.push(Act::NewTab(side, target));
    }
    if response.secondary_clicked() {
        // Right-clicking something else than the marked items is about that.
        if !is_marked {
            tab.unmark_all();
        }
        tab.set_cursor(index);
        acts.push(Act::Activate(side));
    }
    response.context_menu(|ui| item_menu(ui, acts));
}

fn click(tab: &mut Tab, index: usize, modifiers: Modifiers) {
    if modifiers.command {
        tab.toggle_mark(index);
        tab.set_cursor(index);
    } else if modifiers.shift {
        let (from, to) = (tab.cursor().min(index), tab.cursor().max(index));
        tab.mark_rows(from..to + 1, true);
        tab.set_cursor(index);
    } else {
        tab.set_cursor(index);
    }
}

/// Shows next to the pointer what is being dragged.
fn drag_hint(ui: &Ui, tab: &Tab) {
    let Some(position) = ui.ctx().pointer_latest_pos() else {
        return;
    };
    let chosen = tab.chosen();
    let text = match &chosen[..] {
        [] => return,
        [entry] => format::name(entry),
        many => fill(t().items, &[&many.len()]),
    };
    let p = palette(ui);
    let font = theme::medium(13.0);
    let width = text_width(ui, &text, font.clone()) + 20.0;
    let area = Rect::from_min_size(position + Vec2::splat(12.0), Vec2::new(width, 26.0));
    let painter = ui
        .ctx()
        .layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::new("dragged")));
    painter.rect_filled(area, 6.0, p.accent);
    let center = egui::Align2::CENTER_CENTER;
    painter.text(area.center(), center, text, font, p.on_accent);
}

/// The keys that move the cursor. Returns whether the event was one of them.
pub fn navigate(tab: &mut Tab, key: Key, modifiers: Modifiers) -> bool {
    if modifiers.command || modifiers.alt {
        return false;
    }
    let (cursor, page) = (tab.cursor(), tab.page);
    let to = match key {
        Key::ArrowUp => cursor.saturating_sub(1),
        Key::ArrowDown => cursor + 1,
        Key::PageUp => cursor.saturating_sub(page),
        Key::PageDown => cursor + page,
        Key::Home => 0,
        Key::End => usize::MAX,
        _ => return false,
    };
    tab.move_cursor(to, modifiers.shift);
    true
}

fn item_menu(ui: &mut Ui, acts: &mut Vec<Act>) {
    super::bars::menu_items(ui, PaneMenu::Item, acts);
}

fn folder_menu(ui: &mut Ui, acts: &mut Vec<Act>) {
    super::bars::menu_items(ui, PaneMenu::Folder, acts);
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
