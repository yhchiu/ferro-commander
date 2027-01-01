//! The list of files in a pane.
//!
//! What all views have in common is here: scrolling, the cursor, marks and the
//! mouse. A view says how its items are arranged and draws what is in them.

pub mod about;
pub mod again;
mod brief;
mod details;
mod gallery;
mod icons;
pub mod naming;

pub use icons::{file_icon, large_icon};

use self::about::Hint;
use super::{line, line_or_cut, settings_link, text_width};
use crate::{
    app::{Act, PaneMenu},
    columns::{Columns, Widths},
    dragging::Dragged,
    format,
    grid::Flow,
    i18n::{fill, t},
    keys::Command,
    orders::COLUMNS,
    playing, remarks,
    settings::{Settings, View},
    tab::{Row, Tab, Waiting},
    theme::{self, palette},
    thumbnails::Thumbnails,
};
use egui::{
    Align, CornerRadius, EventFilter, FontId, Id, Key, Label, Modifiers, PointerButton, Rect,
    Response, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo,
    WidgetType, vec2,
};
use egui_phosphor::regular as icon;
use ferro_core::sort::Column;

const PADDING: f32 = 10.0;
/// The height of the titles.
pub const HEADER: f32 = 26.0;
/// Room for an icon and the gap behind it.
const ICON: f32 = 26.0;
/// Room for the sign behind the name of a file that is only online.
const CLOUD: f32 = 20.0;

fn row_height(settings: &Settings) -> f32 {
    if settings.compact { 22.0 } else { 27.0 }
}

/// The widget that has the keyboard while a pane is active.
pub fn list_id(side: usize) -> Id {
    Id::new(("files", side))
}

/// The part of a list that is for its items. The rest is for the bar that scrolls down.
fn beside_bar(area: Rect, tab: &Tab, settings: &Settings) -> Rect {
    let grid = match tab.view() {
        View::Details => details::grid(area, settings),
        View::Thumbnails => gallery::grid(area, settings),
        View::Brief => return area,
    };
    let is_long = grid.length(tab.row_count()) > area.height();
    let bar = if is_long { theme::BAR_HELD } else { 0.0 };
    area.with_max_x(area.right() - bar)
}

/// The titles above the list, which sort it. `list` is the area of the list.
pub fn header(
    ui: &mut Ui,
    list: Rect,
    side: usize,
    tab: &Tab,
    settings: &Settings,
    widths: &mut Widths,
    acts: &mut Vec<Act>,
) {
    let size = vec2(ui.available_width(), HEADER);
    let (area, response) = ui.allocate_exact_size(size, Sense::click());
    title_menu(&response, side, acts);
    if tab.view() == View::Details {
        let above = area.with_max_x(beside_bar(list, tab, settings).right());
        details::header(ui, above, side, tab, widths, acts);
    } else {
        sorting(ui, area, side, tab, acts);
    }
    let line = Stroke::new(1.0_f32, palette(ui).border);
    ui.painter().hline(area.x_range(), area.bottom(), line);
}

/// The titles one after the other, for views without columns for them.
fn sorting(ui: &mut Ui, area: Rect, side: usize, tab: &Tab, acts: &mut Vec<Act>) {
    // The arrow of the chosen one must not push the others.
    const ARROW: f32 = 18.0;
    let mut left = area.left() + PADDING + ICON;
    let folder = tab.is_mixed().then_some(Column::Folder);
    let columns = COLUMNS.iter().map(|(column, _)| *column);
    for column in columns.chain(folder) {
        let width = text_width(ui, column_title(column), theme::medium(12.0)) + ARROW;
        let place = Rect::from_x_y_ranges(left..=left + width, area.y_range());
        title(ui, place, side, tab, column, Align::Min, acts);
        left += width + 8.0;
    }
}

pub fn column_title(column: Column) -> &'static str {
    match column {
        Column::Name => t().col_name,
        Column::Extension => t().col_extension,
        Column::Size => t().col_size,
        Column::Modified => t().col_modified,
        Column::Folder => t().folder,
    }
}

/// One title above the list.
fn title(
    ui: &Ui,
    area: Rect,
    side: usize,
    tab: &Tab,
    column: Column,
    align: Align,
    acts: &mut Vec<Act>,
) {
    let p = palette(ui);
    let title = column_title(column);
    let response = ui.interact(area, Id::new(("header", side, title)), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, title));
    let order = tab.order();
    let is_sorted = order.column == column;
    let color = if is_sorted || response.hovered() {
        p.text
    } else {
        p.faint
    };
    let arrow = match order.descending {
        _ if !is_sorted => String::new(),
        true => format!(" {}", icon::CARET_DOWN),
        false => format!(" {}", icon::CARET_UP),
    };
    let text = title.to_owned() + &arrow;
    line(ui, area, &text, theme::medium(12.0), color, align);
    if response.clicked() {
        acts.push(Act::Sort(side, column));
    }
    title_menu(&response, side, acts);
}

/// The menu of the titles, and of the space between them.
fn title_menu(response: &Response, side: usize, acts: &mut Vec<Act>) {
    if response.secondary_clicked() {
        acts.push(Act::Activate(side));
    }
    response.context_menu(|ui| super::bars::command_item(ui, Command::UsualOrder, acts));
}

/// The name of an item on the screen.
struct Name {
    /// Where its letters are.
    place: Rect,
    /// Where the signs end that belong to it.
    end: f32,
    is_cut: bool,
}

/// Icon and name of an item.
fn name(ui: &Ui, area: Rect, tab: &Tab, row: Row, is_marked: bool) -> Name {
    let p = palette(ui);
    let icon_area = Rect::from_min_size(area.min, vec2(18.0, area.height()));
    let area = area.with_min_x(area.left() + ICON);
    let font = FontId::proportional(13.5);
    let entry = match row {
        Row::Parent => {
            let glyph = FontId::proportional(16.0);
            let up = icon::ARROW_BEND_LEFT_UP;
            line(ui, icon_area, up, glyph, p.dim, Align::Center);
            let (place, is_cut) = line_or_cut(ui, area, "..", font, p.dim, Align::Min);
            return Name {
                place,
                end: place.right(),
                is_cut,
            };
        }
        Row::Entry(entry) => entry,
    };
    let faded = file_icon(ui, icon_area, entry, || Some(tab.place(entry)));
    let sign = if entry.online_only { CLOUD } else { 0.0 };
    let area = area.with_max_x(area.right() - sign);
    let (color, font) = if is_marked {
        (p.accent_text, theme::medium(13.5))
    } else {
        (p.text.gamma_multiply(faded), font)
    };
    let (place, is_cut) = line_or_cut(ui, area, &format::name(entry), font, color, Align::Min);
    let mut end = place.right();
    if entry.online_only {
        let sign =
            Rect::from_x_y_ranges(place.right() + 6.0..=place.right() + CLOUD, area.y_range());
        let font = FontId::proportional(13.0);
        line(ui, sign, icon::CLOUD, font, p.dim, Align::Min);
        end = sign.right();
    }
    Name { place, end, is_cut }
}

/// What the list needs besides its tab.
pub struct List<'a> {
    pub side: usize,
    pub is_active: bool,
    /// A menu is open, so a click only closes it.
    pub has_menu: bool,
    pub has_system_menu: bool,
    pub settings: &'a Settings,
    pub widths: &'a Widths,
    pub thumbnails: &'a mut Thumbnails,
    pub acts: &'a mut Vec<Act>,
}

pub fn list(ui: &mut Ui, tab: &mut Tab, mut list: List) {
    let (side, settings) = (list.side, list.settings);
    let acts = &mut *list.acts;
    let p = palette(ui);
    let area = ui.available_rect_before_wrap();
    let id = list_id(side);

    // Lies behind the items and takes what they leave.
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
    if background.clicked() && !list.has_menu {
        tab.unmark_all();
    }
    background.context_menu(|ui| folder_menu(ui, tab, acts));

    if let Some(problem) = tab.problem() {
        waiting(ui, area, side, tab, problem, acts);
    } else if tab.shown_count() == 0 {
        let message = match (tab.is_loaded, tab.filter().is_empty()) {
            (false, _) => t().loading,
            (true, true) if tab.is_mixed() => t().nothing_found,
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

    about::watch_keys(ui);
    let is_ready = list.is_active && !list.has_menu && tab.naming.is_none();
    again::watch(ui, side, is_ready);
    let view = tab.view();
    let area = beside_bar(area, tab, settings);
    let grid = match view {
        View::Details => details::grid(area, settings),
        View::Brief => brief::grid(ui, area, tab, settings),
        View::Thumbnails => {
            if let Some(size) = gallery::turned(ui, area, settings.thumbnail_size) {
                acts.push(Act::SetThumbnailSize(size));
            }
            gallery::grid(area, settings)
        }
    };
    // The cursor stays in sight when the items move to other places.
    tab.reveal |= !grid.has_same_lines(&tab.grid);
    tab.grid = grid;
    let count = tab.row_count();
    let columns = details::columns(area, tab, list.widths);
    // For lists that go to the right. Few mice have a wheel for that.
    ui.style_mut().always_scroll_the_only_direction = true;
    ScrollArea::new([grid.flow == Flow::Right, grid.flow == Flow::Down])
        .id_salt((side, view))
        .auto_shrink(false)
        .show_viewport(ui, |ui, viewport| {
            match grid.flow {
                Flow::Down => ui.set_height(grid.length(count)),
                Flow::Right => ui.set_width(grid.length(count)),
            }
            let place = |index| grid.place(index, area, viewport.min.to_vec2());
            for index in grid.visible(viewport, count) {
                item(ui, place(index), index, tab, &columns, &mut list);
            }
            let named = tab.naming.as_ref().map(|naming| tab.find(naming.key()));
            match named {
                Some(Some(row)) => {
                    let area = match view {
                        View::Details => details::name_place(place(row), &columns),
                        View::Brief => brief::name_place(place(row), ui.clip_rect().right()),
                        View::Thumbnails => gallery::name_place(place(row), settings),
                    };
                    naming::show(ui, area, side, list.is_active, row, tab, list.acts);
                }
                // It is gone.
                Some(None) if !tab.is_loading() => tab.naming = None,
                _ => {}
            }
            if std::mem::take(&mut tab.reveal) {
                ui.scroll_to_rect(place(tab.cursor()), None);
            }
        });
    again::wait(ui, tab, is_ready, list.acts);
    // Dropping between the items means this folder.
    if let Some(dragged) = background.dnd_release_payload::<Dragged>() {
        list.acts.push(Act::Dropped(dragged, tab.location.clone()));
    }
}

/// What a tab shows instead of files that it cannot show now.
fn waiting(
    ui: &mut Ui,
    area: Rect,
    side: usize,
    tab: &Tab,
    problem: &Waiting,
    acts: &mut Vec<Act>,
) {
    let p = palette(ui);
    let (reason, wish) = match problem {
        Waiting::Offline(_) => (t().not_connected.to_owned(), t().connect),
        Waiting::Unanswered => (t().archive_locked.to_owned(), t().cmd_open),
        Waiting::ToCopy(bytes) => (
            fill(t().err_copy_first, &[&format::size(*bytes)]),
            t().cmd_open,
        ),
        Waiting::Failed(error) => (format::error(error), t().retry),
        Waiting::Unseen => return,
    };
    let width = (area.width() - 32.0).clamp(80.0, 420.0);
    let place = Rect::from_center_size(area.center(), Vec2::new(width, 130.0)).intersect(area);
    let mut ui = ui.new_child(UiBuilder::new().max_rect(place));
    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        let title = RichText::new(format::location(&tab.location)).size(13.5);
        ui.add(Label::new(title.color(p.text)).truncate());
        ui.add(Label::new(RichText::new(reason).color(p.dim)).wrap());
        ui.add_space(4.0);
        if ui.button(wish).clicked() {
            acts.push(Act::Activate(side));
            acts.push(Act::Run(Command::Refresh));
        }
        if let Waiting::Failed(error) = problem {
            settings_link(ui, error.shortage.as_deref(), acts);
        }
    });
}

/// One item of the list, whatever the view shows of it.
fn item(ui: &mut Ui, area: Rect, index: usize, tab: &mut Tab, columns: &Columns, list: &mut List) {
    let (side, is_active, settings) = (list.side, list.is_active, list.settings);
    let acts = &mut *list.acts;
    let p = palette(ui);
    let is_cursor = index == tab.cursor();
    let Some(row) = tab.row(index) else { return };
    let (name, is_marked) = match row {
        Row::Parent => (t().parent_row.to_owned(), false),
        Row::Entry(entry) => (format::name(entry), tab.is_marked(entry)),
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

    let shown = match tab.view() {
        View::Details => details::draw(ui, area, tab, columns, row, is_marked),
        View::Brief => brief::draw(ui, area, tab, row, is_marked),
        View::Thumbnails => gallery::draw(ui, area, tab, row, is_marked, list.thumbnails, settings),
    };
    // Nothing may be in the way of a menu or of a new name.
    let response = match row {
        Row::Entry(item)
            if !list.has_menu
                && tab.naming.is_none()
                && about::is_resting(ui, &response)
                && let Some(mut hint) = Hint::new(tab, item, shown.is_cut, settings.file_hints) =>
        {
            response.on_hover_ui(|ui| {
                if settings.file_hints
                    && let Some(remarks) = remarks::get(ui.ctx(), &tab.place(item), item)
                {
                    hint.add(remarks);
                }
                hint.show(ui);
            })
        }
        _ => response,
    };

    // Folders take what is dropped on them.
    let folder = match row {
        Row::Parent if tab.is_mixed() => Some(tab.location.path.clone()),
        Row::Parent => tab.location.path.parent(),
        Row::Entry(entry) if entry.kind.is_dir_like() => Some(tab.place(entry).path),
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
        acts.push(Act::Dropped(dragged, target.clone()));
    }

    // Mouse
    let modifiers = ui.input(|input| input.modifiers);
    if response.drag_started_by(PointerButton::Primary) && row != Row::Parent {
        acts.push(Act::Activate(side));
        tab.press(index);
        response.dnd_set_drag_payload(Dragged::Side(side));
    }
    if response.dragged() && response.dnd_hover_payload::<Dragged>().is_none() {
        drag_hint(ui, tab);
    }
    if response.clicked() && !list.has_menu {
        let is_again = settings.rename_with_click
            && again::is_meant(ui, side, tab, index, shown.place, &response);
        tab.click(index, modifiers.command, modifiers.shift);
        if is_again {
            again::begin(ui, tab, index);
        }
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
        tab.press(index);
        acts.push(Act::Activate(side));
    }
    response.context_menu(|ui| item_menu(ui, side, tab, list.has_system_menu, settings, acts));
}

/// Shows next to the pointer what is being dragged.
fn drag_hint(ui: &Ui, tab: &Tab) {
    let Some(position) = ui.ctx().pointer_latest_pos() else {
        return;
    };
    if !ui.ctx().content_rect().contains(position) {
        // Outside, the system shows what is going on.
        return;
    }
    let text = match tab.marked_count() {
        0 | 1 => match tab.chosen().first() {
            Some(entry) => format::name(entry),
            None => return,
        },
        many => fill(t().items, &[&many]),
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
    let key = match (tab.view(), key) {
        // Nothing is at the sides of this list, so they are a short way to its ends.
        (View::Details, Key::ArrowLeft) => Key::Home,
        (View::Details, Key::ArrowRight) => Key::End,
        _ => key,
    };
    let Some(to) = tab.grid.step(key, tab.cursor(), tab.row_count()) else {
        return false;
    };
    tab.move_cursor(to, modifiers.shift);
    true
}

fn item_menu(
    ui: &mut Ui,
    side: usize,
    tab: &Tab,
    has_system_menu: bool,
    settings: &Settings,
    acts: &mut Vec<Act>,
) {
    super::bars::long_menu(ui, |ui| {
        let current = tab.current();
        let is_for_viewer = current.is_some_and(|item| settings.prefers_viewer(item));
        let is_known = |item| tab.is_known_to_others(Some(item));
        let is_played = settings.play_from_servers
            && current.is_some_and(|item| playing::is_playable(&item.name) && !is_known(item));
        super::bars::menu_items(ui, PaneMenu::Item, tab, is_for_viewer, is_played, acts);
        if has_system_menu && tab.current().is_some_and(is_known) {
            ui.separator();
            if super::bars::entry(ui, icon::LIST_PLUS, t().menu_of_system, "").clicked() {
                acts.push(Act::SystemMenu(side));
            }
        }
    });
}

fn folder_menu(ui: &mut Ui, tab: &Tab, acts: &mut Vec<Act>) {
    super::bars::long_menu(ui, |ui| {
        super::bars::menu_items(ui, PaneMenu::Folder, tab, false, false, acts)
    });
}
