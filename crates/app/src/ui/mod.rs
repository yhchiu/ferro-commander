//! What the window shows. Nothing here changes files or folders: the parts
//! return wishes, which [`crate::app::App`] carries out.

pub mod archive_options;
pub mod bars;
pub mod checksum;
mod colored;
pub mod compare;
pub mod connect;
mod crumbs;
pub mod dialogs;
pub mod duplicates;
pub mod editor;
pub mod extract;
pub mod favorite;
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
pub mod listing;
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
pub mod spots;
pub mod symbol;
pub mod sync;
pub mod temporary;
pub mod toasts;
pub mod toolbar;
mod toolbar_editor;
pub mod trash;
pub mod unfinished;
pub mod unlock;
pub mod viewer;
pub mod zoom;

use self::symbol::Symbol;
use crate::{
    app::Act,
    format,
    i18n::t,
    theme::{self, palette},
};
use egui::{
    Align, Align2, Button, Color32, ComboBox, Context, CornerRadius, FontId, Galley, Id, Label,
    Link, Rect, Response, RichText, Sense, Stroke, Ui, Vec2, WidgetInfo, WidgetType,
    text::{LayoutJob, TextWrapping},
};

use ferro_core::{Location, jobs::Action};
use ferro_memory::Doing;
use ferro_vfs::{Shortage, VfsError};
use std::{borrow::Cow, sync::Arc};
use unicode_segmentation::UnicodeSegmentation;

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

    /// What it needs memory for.
    fn doing(&self) -> Doing;

    /// The file that it shows, if that may take long.
    fn place(&self) -> Option<&Location> {
        None
    }

    /// The files that it shows or changes.
    fn places(&self) -> Vec<&Location> {
        self.place().into_iter().collect()
    }

    /// Whether closing it now would lose something.
    fn has_changes(&self) -> bool {
        false
    }

    /// Whether it is changing files. Then it does not close.
    fn is_working(&self) -> bool {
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

/// A text without a part of its middle if it needs more room, so that its beginning and its end
/// stay. Names end with what kind of file they are, and paths with the file.
pub fn shortened<'a>(ui: &Ui, text: &'a str, font: FontId, room: f32) -> Cow<'a, str> {
    with_gap(ui, text, font, room, 0.5)
}

/// The same without a part of its beginning. The last folders of a path matter most.
pub fn ending<'a>(ui: &Ui, text: &'a str, font: FontId, room: f32) -> Cow<'a, str> {
    with_gap(ui, text, font, room, 0.0)
}

/// `share` is how much of the room the beginning gets.
fn with_gap<'a>(ui: &Ui, text: &'a str, font: FontId, room: f32, share: f32) -> Cow<'a, str> {
    const GAP: &str = "…";
    let gap = text_width(ui, GAP, font.clone());
    let layout = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font, Color32::WHITE);
    let width = layout.size().x;
    if width <= room {
        return text.into();
    }
    // Where each character begins. Some letters are several of them.
    let glyphs = layout.rows.iter().flat_map(|row| &row.glyphs);
    let starts: Vec<f32> = glyphs.map(|glyph| glyph.pos.x).collect();
    let (start, end) = around_gap(text, &starts, width, room - gap, share);
    format!(
        "{}{GAP}{}",
        text[..start].trim_end(),
        text[end..].trim_start()
    )
    .into()
}

/// How much of the beginning and of the end of a text fit into the room together, in bytes.
/// `starts` tells where each character begins.
fn around_gap(text: &str, starts: &[f32], width: f32, room: f32, share: f32) -> (usize, usize) {
    let mut count = 0;
    let letters: Vec<(usize, f32)> = text
        .grapheme_indices(true)
        .map(|(at, letter)| {
            let start = starts.get(count).copied().unwrap_or(width);
            count += letter.chars().count();
            (at, start)
        })
        .collect();
    let first = letters
        .iter()
        .rev()
        .find(|(_, start)| *start <= room * share);
    let (start, used) = first.copied().unwrap_or_default();
    let last = letters
        .iter()
        .find(|(_, start)| width - start <= room - used);
    (start, last.map_or(text.len(), |(at, _)| (*at).max(start)))
}

/// A square button that consists of an icon.
pub fn icon_button(ui: &mut Ui, icon: &str, label: &str, size: f32) -> Response {
    icon_button_at(ui, icon, label, size, false)
}

/// The same, highlighted if `on`.
pub fn icon_button_at(ui: &mut Ui, icon: &str, label: &str, size: f32, on: bool) -> Response {
    let response = plain_icon_button(ui, icon.into(), label, size, on);
    match label.is_empty() {
        true => response,
        false => response.on_hover_text(label),
    }
}

/// The same with a hint that is not only its name.
pub fn icon_button_with<'a>(
    ui: &mut Ui,
    symbol: impl Into<Symbol<'a>>,
    label: &str,
    hint: impl FnOnce(&mut Ui),
    size: f32,
    on: bool,
) -> Response {
    plain_icon_button(ui, symbol.into(), label, size, on).on_hover_ui(hint)
}

fn plain_icon_button(ui: &mut Ui, symbol: Symbol, label: &str, size: f32, on: bool) -> Response {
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
    symbol.paint(ui, area, (size * 0.58).round(), color);
    response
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

/// Tells why whoever goes back in an archive has to wait.
pub struct SlowNote {
    text: Arc<Galley>,
    link: f32,
}

impl SlowNote {
    const SYMBOL: f32 = 20.0;

    /// The text gets a second line if the first one is not enough.
    pub fn new(ui: &Ui, shortage: &Shortage, width: f32) -> Self {
        let font = FontId::proportional(12.0);
        let link = text_width(ui, t().temporary_change, font.clone());
        let color = palette(ui).dim;
        let mut text = LayoutJob::simple(format::slow(shortage), font, color, 0.0);
        text.wrap = TextWrapping {
            max_width: width - Self::SYMBOL - link - 12.0,
            max_rows: 2,
            ..Default::default()
        };
        let text = ui.fonts_mut(|fonts| fonts.layout_job(text));
        Self { text, link }
    }

    pub fn height(&self) -> f32 {
        self.text.size().y + 13.0
    }

    pub fn show(self, ui: &mut Ui, area: Rect, acts: &mut Vec<Act>) {
        let p = palette(ui);
        let symbol = egui_phosphor::regular::WARNING_CIRCLE;
        let font = FontId::proportional(15.0);
        line(ui, area, symbol, font, p.warning, Align::Min);
        let place = area.with_min_x(area.left() + Self::SYMBOL);
        let place = Align2::LEFT_CENTER.align_size_within_rect(self.text.size(), place);
        let response = ui.interact(place, ui.id().with("slow"), Sense::hover());
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, &self.text.job.text));
        if self.text.elided {
            response.on_hover_text(&self.text.job.text);
        }
        ui.painter().galley(place.min, self.text, p.dim);
        let link = RichText::new(t().temporary_change).size(12.0);
        let place = area.with_min_x(area.right() - self.link);
        if ui.put(place, Link::new(link)).clicked() {
            acts.push(Act::OpenSettings(settings::Category::Temporary));
        }
    }
}

/// Says what went wrong, and leads to the settings if they can help.
pub fn failure(ui: &mut Ui, error: &VfsError, acts: &mut Vec<Act>) {
    complaint(ui, &format::error(error));
    settings_link(ui, error.shortage.as_deref(), acts);
}

/// Leads to the settings for temporary files if these are the reason. Returns whether the
/// user goes there.
pub fn settings_link(ui: &mut Ui, shortage: Option<&Shortage>, acts: &mut Vec<Act>) -> bool {
    let is_wanted = shortage.is_some_and(|shortage| shortage.is_temporary)
        && ui.link(t().temporary_change).clicked();
    if is_wanted {
        acts.push(Act::OpenSettings(settings::Category::Temporary));
    }
    is_wanted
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Shortens a text whose characters are all ten points wide, except for those that belong
    /// to the letter before them.
    fn cut(text: &str, room: f32) -> String {
        cut_with(text, room, 0.5)
    }

    fn cut_with(text: &str, room: f32, share: f32) -> String {
        let mut width = 0.0;
        let starts = text.chars().map(|c| {
            let start = width;
            width += if matches!(c, '\u{300}'..='\u{36F}' | '\u{200D}' | '\u{FE0F}') {
                0.0
            } else {
                10.0
            };
            start
        });
        let starts: Vec<_> = starts.collect();
        let (start, end) = around_gap(text, &starts, width, room - 10.0, share);
        format!("{}…{}", &text[..start], &text[end..])
    }

    #[test]
    fn the_middle_of_long_texts_is_left_out() {
        assert_eq!(cut("abcdefghij.txt", 100.0), "abcd…j.txt");
        assert_eq!(cut("abcdefghij.txt", 90.0), "abcd….txt");
        assert_eq!(cut("一二三四五六七八九十.txt", 80.0), "一二三….txt");
        // Not even the end has room.
        assert_eq!(cut("abc", 25.0), "…c");
        assert_eq!(cut("abc", 10.0), "…");
        assert_eq!(cut("abc", 0.0), "…");
        assert_eq!(cut("", 0.0), "…");
        // Or only the end is left.
        assert_eq!(cut_with("one/two/three", 90.0, 0.0), "…wo/three");
        assert_eq!(cut_with("one/two/three", 10.0, 0.0), "…");
    }

    #[test]
    fn letters_stay_whole() {
        // An accent of its own, and a family of three persons
        let accents = "e\u{301}".repeat(9);
        assert_eq!(cut(&accents, 50.0), "e\u{301}e\u{301}…e\u{301}e\u{301}");
        let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
        let families = family.repeat(5);
        assert_eq!(cut(&families, 80.0), format!("{family}…{family}"));
        assert_eq!(cut(&families, 60.0), format!("…{family}"));
    }
}
