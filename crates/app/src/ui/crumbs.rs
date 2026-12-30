//! The path of a pane, as parts that can be clicked.

use super::{
    bars, icon_button, line, note,
    spots::{self, Spot},
    text_width,
};
use crate::{
    app::{Act, Shared},
    dragging::Dragged,
    format,
    i18n::t,
    keys::Command,
    source::Source,
    tab::Tab,
    theme::{self, Palette, palette},
};
use egui::{
    Align, Button, CornerRadius, FontId, Id, Popup, Rect, RichText, Sense, SetOpenCommand, Shape,
    Stroke, StrokeKind, Ui, UiBuilder, WidgetInfo, WidgetType, pos2, vec2,
};
use egui_phosphor::regular as icon;
use ferro_core::Location;
use ferro_vfs::{Caps, VPath};

/// Between two parts, for the sign there.
const GAP: f32 = 14.0;
/// At both sides of a name.
const MARGIN: f32 = 6.0;
/// For the arrow after the first part.
const ARROW: f32 = 13.0;
/// For the button with the folders that have no room.
const MORE: f32 = 24.0;
/// The last folder has at least this if it is that long.
const LEAST: f32 = 40.0;

/// Icon and explanation of a list that is not just a folder.
pub fn source(tab: &Tab) -> Option<(&'static str, &'static str)> {
    match tab.source() {
        Source::Folder => None,
        Source::Places(_) => Some((icon::MAGNIFYING_GLASS, t().results)),
        Source::Below => Some((Command::Flat.icon(), Command::Flat.title())),
    }
}

/// The folders on the way to a place, with their names. An archive is one of them.
fn parts(location: &Location) -> Vec<(String, Location)> {
    let mut place = Location::new(location.fs.clone(), VPath::root());
    let mut parts = match location.file() {
        Some(file) => {
            let mut parts = parts(&file);
            // Not the file itself, but what is in it.
            if let Some((name, target)) = parts.last_mut() {
                *name = format!("{}  {name}", icon::FILE_ZIP);
                *target = place.clone();
            }
            parts
        }
        None => {
            let name = if !location.fs.caps().has(Caps::LOCAL) {
                format!("{}  {}", icon::GLOBE_SIMPLE, location.fs.label())
            } else if cfg!(windows) {
                icon::DESKTOP.to_owned()
            } else {
                icon::HARD_DRIVE.to_owned()
            };
            vec![(name, place.clone())]
        }
    };
    for segment in location.path.segments() {
        place = place.child(segment);
        let name = ferro_vfs::names::display(segment).into_owned();
        parts.push((name, place.clone()));
    }
    parts
}

/// Which parts there is room for.
#[derive(Debug, PartialEq)]
struct Shown {
    /// The width of the first part with its arrow. It is always there.
    root: f32,
    /// The next part that is shown.
    next: usize,
    /// Whether there is a button for the parts between them.
    has_more: bool,
    /// Whether there is a sign after that button as well.
    has_sign: bool,
}

/// `widths` are those of the parts.
fn shown(widths: &[f32], room: f32) -> Shown {
    let root = widths[0] + ARROW;
    let Some(last) = widths[1..].last() else {
        return Shown {
            root: root.min(room),
            next: 1,
            has_more: false,
            has_sign: true,
        };
    };
    let all: f32 = widths[1..].iter().map(|width| GAP + width).sum();
    if root + all <= room {
        return Shown {
            root,
            next: 1,
            has_more: false,
            has_sign: true,
        };
    }
    // The name of a server can be long, but the last folders matter most.
    let symbol = 28.0 + ARROW;
    let root = root.min((room * 0.4).max(symbol));
    let mut next = widths.len() - 1;
    let mut used = root + GAP + last;
    while next > 1 {
        let more = if next > 2 { MORE } else { 0.0 };
        let needed = used + GAP + widths[next - 1] + more;
        if needed > room {
            break;
        }
        used = needed - more;
        next -= 1;
    }
    let has_room = |gap| root + MORE + gap + last.min(LEAST) <= room;
    Shown {
        root,
        next,
        has_more: next > 1 && has_room(0.0),
        has_sign: next == 1 || has_room(GAP),
    }
}

pub fn show(ui: &mut Ui, area: Rect, side: usize, tab: &Tab, shared: &Shared, acts: &mut Vec<Act>) {
    let p = palette(ui);
    let location = &tab.location;
    let background = ui.interact(area, Id::new(("crumbs", side)), Sense::click());
    let radius = CornerRadius::same(theme::RADIUS);
    ui.painter().rect_filled(area, radius, p.raised);
    if background.hovered() {
        let stroke = Stroke::new(1.0_f32, p.border);
        ui.painter()
            .rect_stroke(area, radius, stroke, StrokeKind::Inside);
    }

    let mut parts = parts(location);
    let source = source(tab);
    // The room here is for the path.
    if let Some((symbol, _)) = source {
        parts.push((symbol.to_owned(), location.clone()));
    }

    let font = FontId::proportional(13.0);
    let strong = theme::medium(13.0);
    let widths = parts.iter();
    let widths = widths.map(|(text, _)| text_width(ui, text, strong.clone()) + 2.0 * MARGIN);
    let widths: Vec<_> = widths.collect();
    let shown = shown(&widths, area.width() - 8.0);

    let mut left = area.left() + 4.0;
    let place = |left: f32, width: f32| {
        Rect::from_min_size(
            pos2(left, area.top() + 2.0),
            vec2(width, area.height() - 4.0),
        )
    };
    let hidden = 1..shown.next;
    for (index, (text, target)) in parts.iter().enumerate() {
        if hidden.contains(&index) {
            if index > 1 || !shown.has_more {
                continue;
            }
            let builder = UiBuilder::new().max_rect(place(left, MORE)).id_salt("more");
            let more = icon_button(
                &mut ui.new_child(builder),
                icon::DOTS_THREE,
                t().more_folders,
                MORE,
            );
            Popup::menu(&more).show(|ui| {
                bars::long_menu(ui, |ui| {
                    for (text, place) in parts[hidden.clone()].iter().rev() {
                        if ui.button(text).clicked() {
                            acts.push(Act::GoToPlace(side, place.clone()));
                        }
                    }
                });
            });
            left += MORE;
            continue;
        }
        if index > 0 && shown.has_sign {
            let caret = place(left, GAP);
            line(
                ui,
                caret,
                icon::CARET_RIGHT,
                FontId::proportional(10.0),
                p.faint,
                Align::Center,
            );
            left += GAP;
        }
        let width = match index {
            0 => shown.root - ARROW,
            _ => widths[index].min(area.right() - left - 2.0),
        };
        let spot = place(left, width);
        left += width;
        let is_last = index + 1 == parts.len();
        let mut response = ui.interact(spot, Id::new(("crumb", side, index)), Sense::click());
        let source = source.filter(|_| is_last).map(|(_, name)| name);
        let label = source.unwrap_or(text);
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Link, true, label));
        if let Some(name) = source {
            response = response.on_hover_text(name);
        }
        if response.hovered() {
            ui.painter().rect_filled(spot, radius, p.hover);
        }
        let (font, color) = if is_last {
            (strong.clone(), p.text)
        } else {
            (font.clone(), p.dim)
        };
        line(
            ui,
            spot.shrink2(vec2(MARGIN, 0.0)),
            text,
            font,
            color,
            Align::Min,
        );
        if index == 0 {
            let arrow = place(left, ARROW);
            left += ARROW;
            other_places(ui, arrow, &response, side, tab, shared, acts);
        }
        if response.clicked() && source.is_none() {
            acts.push(Act::GoToPlace(side, target.clone()));
        }
        if let Some(dragged) = response.dnd_release_payload::<Dragged>() {
            acts.push(Act::Dropped(dragged, target.clone()));
        }
    }
    if background.on_hover_text(t().cmd_go_to).clicked() {
        acts.push(Act::Activate(side));
        acts.push(Act::Run(Command::GoTo));
    }
}

/// The arrow at the first part of a path. It opens a menu with all that the sidebar has, and
/// so does a right click on that part.
fn other_places(
    ui: &Ui,
    area: Rect,
    root: &egui::Response,
    side: usize,
    tab: &Tab,
    shared: &Shared,
    acts: &mut Vec<Act>,
) {
    let p = palette(ui);
    let id = Id::new(("other places", side));
    let arrow = ui.interact(area, id.with("arrow"), Sense::click());
    arrow.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, t().other_places));
    let is_open = Popup::is_id_open(ui.ctx(), id);
    if arrow.hovered() || is_open {
        let radius = CornerRadius::same(theme::RADIUS);
        ui.painter().rect_filled(area, radius, p.hover);
    }
    let color = if arrow.hovered() || is_open {
        p.text
    } else {
        p.dim
    };
    // At the lower right of the symbol, and easier to see than a sign of the font.
    let top = pos2(area.left() + 4.0, area.center().y + 2.5);
    let corners = [vec2(-3.5, 0.0), vec2(3.5, 0.0), vec2(0.0, 4.0)];
    let corners = corners.map(|corner| top + corner);
    let triangle = Shape::convex_polygon(corners.to_vec(), color, Stroke::NONE);
    ui.painter().add(triangle);
    let is_wanted = arrow.clicked() || arrow.secondary_clicked() || root.secondary_clicked();
    let arrow = arrow.on_hover_text(t().other_places);
    Popup::menu(&arrow)
        .id(id)
        .anchor(root.rect.union(area))
        .open_memory(is_wanted.then_some(SetOpenCommand::Toggle))
        .show(|ui| places(ui, side, tab, shared, acts));
}

/// Shows everything from the sidebar, to open it in this pane.
fn places(ui: &mut Ui, side: usize, tab: &Tab, shared: &Shared, acts: &mut Vec<Act>) {
    ui.spacing_mut().item_spacing.y = 2.0;
    let here = tab.location.outermost();
    bars::long_menu(ui, |ui| {
        for (index, group) in spots::groups(shared).iter().enumerate() {
            if index > 0 {
                ui.separator();
            }
            note(ui, group.title);
            for spot in &group.spots {
                let act = spot.open(side, shared);
                let entry = entry(spot, spot.is_at(&here, shared), palette(ui));
                if ui.add_enabled(act.is_some(), entry).clicked() {
                    // Everything else is for the active pane.
                    acts.push(Act::Activate(side));
                    acts.extend(act);
                }
            }
        }
    });
}

fn entry(spot: &Spot, is_here: bool, p: &Palette) -> Button<'static> {
    /// More letters would make the menu too wide.
    const MOST: usize = 40;
    let color = match (is_here, spot.is_faded) {
        (true, _) => p.accent_text,
        (false, true) => p.dim,
        (false, false) => p.text,
    };
    let symbol = RichText::new(spot.icon).size(16.0).color(color);
    let name = format::start_of(&spot.name, MOST);
    let name = RichText::new(format!(" {name}")).color(color);
    let more = RichText::new(format::end_of(&spot.note, MOST));
    Button::selectable(is_here, (symbol, name))
        .right_text(more.color(p.faint).size(12.0))
        .min_size(vec2(230.0, 0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_part_and_the_last_ones_are_shown() {
        // What is shown of the parts, as a text.
        let check = |widths: &[f32], room, expected: &str| {
            let found = shown(widths, room);
            let mut used = found.root;
            let mut text = "root".to_owned();
            if found.has_more {
                used += MORE;
                text += " …";
            }
            let last = widths.len() - 1;
            for (index, width) in widths.iter().enumerate().skip(found.next) {
                if found.has_sign {
                    used += GAP;
                    text += " >";
                }
                // The last one takes what there is.
                let width = if index == last {
                    width.min(room - used)
                } else {
                    *width
                };
                assert!(
                    index < last || width >= LEAST.min(widths[last]),
                    "{room}: {width}"
                );
                used += width;
                text += &format!(" {index}");
            }
            assert_eq!(text, expected, "{room}");
            assert!(used <= room, "{room}: {used}");
        };
        // 38 for the first part, and 14 before each other one
        let folders = [25.0, 60.0, 80.0, 100.0];
        check(&folders, 320.0, "root > 1 > 2 > 3");
        check(&folders, 319.0, "root … > 2 > 3");
        check(&folders, 270.0, "root … > 2 > 3");
        check(&folders, 269.0, "root … > 3");
        check(&folders, 116.0, "root … > 3");
        // Smaller ones need every bit of it.
        check(&folders, 115.0, "root … 3");
        check(&folders, 102.0, "root … 3");
        check(&folders, 101.0, "root 3");
        check(&[25.0, 60.0], 112.0, "root > 1");
        check(&[25.0, 60.0], 105.0, "root > 1");
        check(&[25.0], 40.0, "root");
        // Names of servers become shorter if the folders need the room.
        let server = [200.0, 60.0, 90.0];
        check(&server, 391.0, "root > 1 > 2");
        check(&server, 390.0, "root > 1 > 2");
        assert_eq!(shown(&server, 391.0).root, 213.0);
        assert_eq!(shown(&server, 390.0).root, 156.0);
        check(&server, 280.0, "root … > 2");
        assert_eq!(shown(&[200.0], 100.0).root, 100.0);
    }
}
