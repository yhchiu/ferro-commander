//! What the window shows. Nothing here changes files or folders: the parts
//! return wishes, which [`crate::app::App`] carries out.

pub mod archive_options;
pub mod bars;
pub mod checksum;
mod colored;
pub mod compare;
pub mod connect;
pub mod dialogs;
pub mod duplicates;
pub mod editor;
pub mod extract;
pub mod fields;
pub mod files;
pub mod find;
mod font_list;
mod header;
pub mod history;
pub mod jobs;
pub mod keys;
pub mod links;
pub mod list;
pub mod online;
pub mod open_with;
pub mod pack;
pub mod pane;
pub mod parts;
pub mod properties;
pub mod question;
pub mod rename;
pub mod report;
mod scroll;
pub mod search;
pub mod settings;
pub mod sidebar;
pub mod sync;
pub mod toasts;
pub mod toolbar;
mod toolbar_editor;
pub mod trash;
pub mod unlock;
pub mod viewer;
pub mod zoom;

use crate::{
    app::Act,
    theme::{self, palette},
};
use egui::{
    Align, Align2, Button, Color32, ComboBox, Context, CornerRadius, FontId, Id, Label, Rect,
    Response, RichText, Sense, Stroke, Ui, Vec2, WidgetInfo, WidgetType,
    text::{LayoutJob, TextWrapping},
};

use ferro_core::{Location, jobs::Action};

/// Tells screen readers what a list to choose from is for, and what is chosen.
fn name_list(response: &Response, label: &str, chosen: &str) {
    response.widget_info(|| {
        let mut info = WidgetInfo::labeled(WidgetType::ComboBox, true, label);
        info.current_text_value = Some(chosen.to_owned());
        info
    });
}

/// Something that takes the place of the panes until it is closed.
pub trait Page {
    fn show(&mut self, ui: &mut Ui, acts: &mut Vec<Act>);

    /// For tests: whether nothing is being loaded.
    fn is_idle(&self) -> bool;

    /// Whether closing it now would lose something.
    fn has_changes(&self) -> bool {
        false
    }

    /// What to keep of the page when it closes.
    fn keep(self: Box<Self>) -> Option<Box<search::SearchPage>> {
        None
    }

    /// A file has other contents now.
    fn changed(&mut self, _place: &Location, _context: &Context) {}

    fn job_ended(&mut self, _action: &Action, _context: &Context) {}

    /// The user wants to close the page or the window.
    fn want_to_leave(&mut self, acts: &mut Vec<Act>) {
        acts.push(Act::ClosePage);
    }
}

/// Writes one line, shortened if necessary, and returns where it is.
pub fn line(ui: &Ui, area: Rect, text: &str, font: FontId, color: Color32, align: Align) -> Rect {
    line_or_cut(ui, area, text, font, color, align).0
}

/// The same, and also returns whether the line was shortened.
pub fn line_or_cut(
    ui: &Ui,
    area: Rect,
    text: &str,
    font: FontId,
    color: Color32,
    align: Align,
) -> (Rect, bool) {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = TextWrapping::truncate_at_width(area.width().max(0.0));
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let anchor = match align {
        Align::Min => Align2::LEFT_CENTER,
        Align::Center => Align2::CENTER_CENTER,
        Align::Max => Align2::RIGHT_CENTER,
    };
    let place = anchor.align_size_within_rect(galley.size(), area);
    let is_cut = galley.elided;
    ui.painter().galley(place.min, galley, color);
    (place, is_cut)
}

/// A line without a line break, as wide as it needs to be.
pub fn text_width(ui: &Ui, text: &str, font: FontId) -> f32 {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font, Color32::WHITE);
    galley.size().x
}

/// A square button that consists of an icon.
pub fn icon_button(ui: &mut Ui, icon: &str, label: &str, size: f32) -> Response {
    icon_button_at(ui, icon, label, size, false)
}

/// The same, highlighted if `on`.
pub fn icon_button_at(ui: &mut Ui, icon: &str, label: &str, size: f32, on: bool) -> Response {
    let (area, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let p = palette(ui);
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, label));
    if response.hovered() || response.has_focus() {
        let radius = CornerRadius::same(theme::RADIUS);
        ui.painter().rect_filled(area, radius, p.hover);
    }
    let color = if !enabled {
        p.faint.gamma_multiply(0.6)
    } else if on {
        p.accent_text
    } else if response.hovered() {
        p.text
    } else {
        p.dim
    };
    let font = FontId::proportional((size * 0.58).round());
    let center = Align2::CENTER_CENTER;
    ui.painter().text(area.center(), center, icon, font, color);
    if label.is_empty() {
        response
    } else {
        response.on_hover_text(label)
    }
}

/// A labelled choice of one among several.
pub fn dropdown<'a, T: PartialEq + Clone>(
    ui: &mut Ui,
    id: Id,
    label: &str,
    value: &mut T,
    options: impl IntoIterator<Item = (T, &'a str)>,
) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        note(ui, label);
        let options: Vec<_> = options.into_iter().collect();
        let chosen = options.iter().find(|(option, _)| option == value);
        let chosen = chosen.map_or("", |(_, name)| name);
        let shown = ComboBox::from_id_salt(id)
            .selected_text(chosen)
            .width(ui.available_width())
            // Otherwise there may be more than one can see.
            .height(340.0)
            .show_ui(ui, |ui| {
                for (option, name) in options {
                    ui.selectable_value(value, option, name);
                }
            });
        name_list(&shown.response, label, chosen);
    });
}

/// The button that does what the dialog is for.
pub fn primary_button(ui: &mut Ui, label: &str, danger: bool) -> Response {
    let p = palette(ui);
    let fill = if danger { p.danger } else { p.accent };
    let text = RichText::new(label)
        .color(p.on_accent)
        .font(theme::medium(13.5));
    ui.add(Button::new(text).fill(fill).stroke(Stroke::NONE))
}

/// Text that explains something.
pub fn note(ui: &mut Ui, text: impl Into<String>) -> Response {
    let color = palette(ui).dim;
    ui.label(RichText::new(text).color(color).size(12.5))
}

/// Text about something that went wrong.
pub fn complaint(ui: &mut Ui, text: &str) {
    let color = palette(ui).danger;
    ui.horizontal_top(|ui| {
        ui.label(
            RichText::new(egui_phosphor::regular::WARNING_CIRCLE)
                .color(color)
                .size(16.0),
        );
        ui.add(Label::new(RichText::new(text).color(color)).wrap());
    });
}
