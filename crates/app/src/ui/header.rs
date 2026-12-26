//! Rows of a page that have no room for everything in narrow windows. A part of them gets a row
//! of its own then.

use super::text_width;
use crate::{app::Act, i18n::t};
use egui::{Align, Frame, Id, Layout, Margin, Panel, Rect, TextStyle, Ui, UiBuilder};
use std::hash::Hash;

/// How far everything is from the sides.
const SIDE: i8 = 14;
/// Between the parts.
const GAP: f32 = 12.0;
/// What the title gets at least.
const TITLE: f32 = 200.0;

/// Draws a part from left to right.
pub type Part<T> = fn(&mut T, &mut Ui, &mut Vec<Act>);

/// The first row of a page: what it shows, its options and its buttons. If the window is too
/// narrow for all of them, the options are below.
pub struct Header<T> {
    pub title: Part<T>,
    pub options: Part<T>,
    pub buttons: Part<T>,
}

impl<T> Header<T> {
    /// Draws all parts of a page. The state tells which options and buttons there are now.
    pub fn show(
        &self,
        ui: &mut Ui,
        name: &str,
        state: impl Hash,
        page: &mut T,
        acts: &mut Vec<Act>,
    ) {
        // The parts are as wide as they were when they were last drawn. This changes with the
        // words and their font.
        let words = t().mode_text;
        let look = text_width(ui, words, TextStyle::Body.resolve(ui.style()));
        let id = Id::new((name, state, words, look.to_bits()));
        let known = widths(ui, id);
        let [options, buttons] = known;
        let room = ui.available_width() - 2.0 * f32::from(SIDE);
        let is_wide = TITLE + GAP + options + GAP + buttons <= room;
        let frame = Frame::new().inner_margin(Margin::symmetric(SIDE, 4));

        let mut new = known;
        Panel::top(Id::new((name, "header")))
            .exact_size(44.0)
            .frame(frame)
            .show_separator_line(is_wide)
            .show_inside(ui, |ui| {
                let area = ui.max_rect();
                let row = |from, to| {
                    UiBuilder::new()
                        .max_rect(Rect::from_x_y_ranges(from..=to, area.y_range()))
                        .layout(Layout::left_to_right(Align::Center))
                };
                let mut end = area.right() - buttons;
                let last = row(end, area.right());
                end -= GAP;
                let middle = row(end - options, end);
                if is_wide && options > 0.0 {
                    end -= options + GAP;
                }
                let mut draw = |place, part: Part<T>| {
                    let drawn = ui.scope_builder(place, |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        part(page, ui, acts);
                    });
                    drawn.response.rect.width().ceil()
                };
                // The Tab key goes through them in this order.
                draw(row(area.left(), end), self.title);
                if is_wide {
                    new[0] = draw(middle, self.options);
                }
                new[1] = draw(last, self.buttons);
            });
        if !is_wide {
            Panel::top(Id::new((name, "options")))
                .frame(frame)
                .show_inside(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        (self.options)(page, ui, acts);
                    });
                });
        }
        remember(ui, id, known, new);
    }
}

/// A row of a form with fields, boxes to tick, and a button at the right. If there is not
/// enough room, the boxes are below. The fields get the scale of their width, and the boxes
/// whether they are beside the fields.
pub fn form_row(
    ui: &mut Ui,
    id: Id,
    width: f32,
    fields: impl FnOnce(&mut Ui, f32),
    boxes: impl FnOnce(&mut Ui, bool),
    button: impl FnOnce(&mut Ui),
) {
    let known = widths(ui, id);
    let gap = GAP + ui.spacing().item_spacing.x;
    let room = ui.available_width() - gap - known[1];
    let is_beside = width + gap + known[0] <= room;
    let mut new = known;
    let mut boxes = Some(boxes);
    let mut draw_boxes = |ui: &mut Ui, new: &mut f32| {
        let boxes = boxes.take().expect("they are drawn once");
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            // This is as wide as what is in it.
            *new = ui.scope(|ui| boxes(ui, is_beside)).response.rect.width();
        });
    };
    ui.horizontal(|ui| {
        fields(ui, (room / width).min(1.0));
        if is_beside {
            ui.add_space(GAP);
            draw_boxes(ui, &mut new[0]);
        }
        let layout = Layout::right_to_left(Align::Max);
        new[1] = ui.with_layout(layout, button).response.rect.width();
    });
    if !is_beside {
        draw_boxes(ui, &mut new[0]);
    }
    remember(ui, id, known, new);
}

/// How wide two parts were when they were last drawn.
fn widths(ui: &Ui, id: Id) -> [f32; 2] {
    ui.data(|data| data.get_temp(id)).unwrap_or_default()
}

/// Draws everything again if the parts have another width than they were thought to have.
fn remember(ui: &Ui, id: Id, old: [f32; 2], new: [f32; 2]) {
    if (new[0] - old[0]).abs() > 1.0 || (new[1] - old[1]).abs() > 1.0 {
        ui.data_mut(|data| data.insert_temp(id, new));
        ui.ctx()
            .request_discard("a part of a row is wider or narrower");
    }
}
