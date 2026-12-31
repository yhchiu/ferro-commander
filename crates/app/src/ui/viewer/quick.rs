//! Shows the file under the cursor in the place of the other pane.

use super::{PAUSE, Sheet};
use crate::{
    app::Act,
    format,
    i18n::{fill, t},
    keys::Command,
    source::Item,
    tab::{Row, Tab},
    theme::{self, palette},
    ui::{files::large_icon, icon_button, zoom},
};
use egui::{
    Align, CornerRadius, Event, Key, Label, Layout, Modifiers, Popup, Rect, RichText, Sense,
    Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, WidgetType, vec2,
};
use egui_phosphor::regular as icon;
use ferro_core::Location;
use ferro_memory::Doing;
use ferro_vfs::Kind;
use std::time::Duration;

#[derive(Default)]
pub struct QuickView {
    sheet: Option<Sheet>,
    /// A file that is only online, but that the user wants to see.
    wanted: Option<Location>,
    /// The last click was on what the file has. The keys to copy are about it then.
    is_touched: bool,
}

impl QuickView {
    pub fn is_busy(&self) -> bool {
        self.sheet.as_ref().is_some_and(Sheet::is_busy)
    }

    /// Takes the keys to copy text if the user selected some, and those for the zoom. All
    /// others belong to the list.
    pub fn keys(&mut self, ui: &Ui, acts: &mut Vec<Act>) {
        let Some(sheet) = self.sheet.as_mut().filter(|_| self.is_touched) else {
            return;
        };
        if let Some(zoom) = zoom::keys(ui) {
            sheet.zoom(zoom, acts);
        }
        if ui.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::A)) {
            sheet.select_all();
        }
        let copies = |event: &Event| matches!(event, Event::Copy);
        if sheet.has_selection() && ui.input(|input| input.events.iter().any(copies)) {
            ui.input_mut(|input| input.events.retain(|event| !copies(event)));
            sheet.copy(ui.ctx());
        }
    }

    /// Makes sure that it is about the item under the cursor.
    fn follow(&mut self, tab: &Tab) {
        let item = tab.current();
        // Reading from pipes waits for somebody to write into them.
        let item = item.filter(|item| matches!(item.kind, Kind::File | Kind::LinkToFile));
        let Some(item) = item else {
            self.sheet = None;
            return;
        };
        let place = tab.place(item);
        if self.wanted.as_ref().is_some_and(|wanted| *wanted != place) {
            self.wanted = None;
        }
        // The cursor only passes by, so it must not fetch anything.
        if item.online_only && self.wanted.is_none() {
            self.sheet = None;
            return;
        }
        let is_same = |sheet: &Sheet| {
            let entry = sheet.entry();
            *sheet.place() == place && entry.size == item.size && entry.modified == item.modified
        };
        if !self.sheet.as_ref().is_some_and(is_same) {
            let wait = match self.sheet {
                Some(_) => PAUSE,
                None => Duration::ZERO,
            };
            self.sheet = Some(Sheet::new(place, item.clone().into(), wait).quiet());
            self.is_touched = false;
        }
    }

    pub fn show(&mut self, ui: &mut Ui, area: Rect, tab: &Tab, acts: &mut Vec<Act>) {
        let _busy = ferro_memory::doing(Doing::Viewing);
        self.follow(tab);
        let p = palette(ui);
        let radius = CornerRadius::same(theme::PANE_RADIUS);
        let edge = Stroke::new(1.0_f32, p.border);
        let painter = ui.painter();
        painter.rect(area, radius, p.surface, edge, StrokeKind::Inside);
        let inner = area.shrink2(vec2(12.0, 6.0));
        let builder = UiBuilder::new().max_rect(inner).id_salt("quick-view");
        let mut ui = ui.new_child(builder);
        let ui = &mut ui;
        ui.set_clip_rect(area);
        // For the harness and for screen readers.
        let whole = ui.interact(area, ui.id().with("panel"), Sense::hover());
        whole.widget_info(|| {
            WidgetInfo::labeled(WidgetType::Other, true, Command::QuickView.title())
        });

        let (above, below) = inner.split_top_bottom_at_y(inner.top() + 36.0);
        let (middle, below) = below.split_top_bottom_at_y(below.bottom() - 26.0);
        let above = UiBuilder::new().max_rect(above);
        let above = above.layout(Layout::right_to_left(Align::Center));
        ui.scope_builder(above, |ui| self.header(ui, tab, acts));
        let Some(sheet) = &mut self.sheet else {
            if let Some(item) = tab.current() {
                let is_wanted = about(ui, middle, tab, item);
                self.wanted = is_wanted.then(|| tab.place(item));
            }
            return;
        };
        sheet.poll(ui);
        let pressed = ui.input(|input| {
            let is_pressed = input.pointer.any_pressed();
            input.pointer.interact_pos().filter(|_| is_pressed)
        });
        if let Some(pointer) = pressed.filter(|_| !Popup::is_any_open(ui.ctx())) {
            self.is_touched = middle.contains(pointer);
        }
        let middle = UiBuilder::new().max_rect(middle.shrink2(vec2(0.0, 4.0)));
        ui.scope_builder(middle, |ui| sheet.body(ui, true, acts));
        let below = UiBuilder::new().max_rect(below);
        ui.scope_builder(below.layout(Layout::left_to_right(Align::Center)), |ui| {
            let text = RichText::new(sheet.facts().join("  ·  ")).size(12.0);
            ui.add(Label::new(text.color(p.dim)).truncate());
        });
    }

    fn header(&mut self, ui: &mut Ui, tab: &Tab, acts: &mut Vec<Act>) {
        let p = palette(ui);
        ui.spacing_mut().item_spacing.x = 6.0;
        if icon_button(ui, icon::X, t().close, 26.0).clicked() {
            acts.push(Act::Run(Command::QuickView));
        }
        if let Some(sheet) = &mut self.sheet {
            for (mode, label) in sheet.modes().into_iter().rev() {
                let label = RichText::new(label).size(12.5);
                let is_chosen = sheet.mode() == Some(mode);
                if ui.selectable_label(is_chosen, label).clicked() {
                    sheet.set_mode(mode);
                }
            }
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let glyph = RichText::new(icon::EYE).size(16.0);
            ui.label(glyph.color(p.accent_text));
            let name = match tab.row(tab.cursor()) {
                Some(Row::Entry(item)) => format::name(item),
                Some(Row::Parent) => t().parent_row.to_owned(),
                None => String::new(),
            };
            let name = RichText::new(name).font(theme::semibold(13.5));
            ui.add(Label::new(name).truncate());
        });
    }
}

/// What there is to say about something that is not read. Returns whether the user wants to
/// see it nevertheless.
fn about(ui: &mut Ui, area: Rect, tab: &Tab, item: &Item) -> bool {
    let place = Rect::from_center_size(area.center() - vec2(0.0, 24.0), Vec2::splat(56.0));
    large_icon(ui, place, item, 56.0, || Some(tab.place(item)));
    let below = Rect::from_min_max(
        egui::pos2(area.left(), place.bottom() + 12.0),
        area.right_bottom(),
    );
    let below = UiBuilder::new().max_rect(below);
    ui.scope_builder(below.layout(Layout::top_down(Align::Center)), |ui| {
        let mut facts = vec![format::name(item)];
        facts.extend(item.modified.map(format::time));
        ui.label(RichText::new(facts.join("  ·  ")).color(palette(ui).dim));
        if !item.online_only {
            return false;
        }
        ui.label(RichText::new(t().online_only).color(palette(ui).dim));
        ui.add_space(8.0);
        let label = fill(t().fetch_and_show, &[&format::size(item.size)]);
        ui.button(label).clicked()
    })
    .inner
}
