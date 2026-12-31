//! Shows files, one after the other.

mod article;
mod bytes;
mod long;
mod quick;
mod rows;
mod select;
mod sheet;

pub use quick::QuickView;
pub use sheet::{Mode, Sheet};

use super::{
    Page,
    find::{FindBar, GoBar, Outcome, Step},
    header::Header,
    icon_button, zoom,
};
use crate::{
    app::Act,
    format,
    i18n::t,
    picture::is_picture,
    theme::{self, palette},
};
use egui::{Event, Frame, Key, Label, Margin, Panel, RichText, Ui};
use egui_phosphor::regular as icon;
use ferro_core::Location;
use ferro_memory::Doing;
use ferro_vfs::Entry;
use std::time::Duration;

/// Whoever holds a key down only looks at the file where they stop.
const PAUSE: Duration = Duration::from_millis(150);
/// Larger pictures are not read before they are looked at.
const AHEAD: u64 = 32 << 20;

/// Files to go through, one of which is shown.
pub struct Series {
    files: Vec<(Location, Entry)>,
    at: usize,
}

impl Series {
    /// `at` is the index of the first one to look at.
    pub fn new(files: Vec<(Location, Entry)>, at: usize) -> Self {
        assert!(at < files.len());
        Self { files, at }
    }

    pub fn one(place: Location, entry: Entry) -> Self {
        Self::new(vec![(place, entry)], 0)
    }

    /// Where the first file to look at is.
    pub fn place(&self) -> &Location {
        &self.files[self.at].0
    }

    /// The index of the file that is so many steps away.
    fn away(&self, step: isize) -> Option<usize> {
        let index = self.at.checked_add_signed(step)?;
        (index < self.files.len()).then_some(index)
    }

    fn open(&self, index: usize, wait: Duration) -> Sheet {
        let (place, entry) = self.files[index].clone();
        Sheet::new(place, entry, wait)
    }
}

pub struct Viewer {
    series: Series,
    /// Where the user started.
    first: usize,
    sheet: Sheet,
    /// Pictures before and after this one, so that they appear at once.
    near: Vec<Sheet>,
    /// The direction in which the user goes.
    step: isize,
    wrap: bool,
    find: FindBar,
    go: GoBar,
}

impl Viewer {
    pub fn new(series: Series) -> Self {
        Self {
            sheet: series.open(series.at, Duration::ZERO),
            first: series.at,
            series,
            near: Vec::new(),
            step: 1,
            wrap: true,
            find: FindBar::new("viewer-find"),
            go: GoBar::new("viewer-go"),
        }
    }

    /// Goes to the next or the previous file.
    fn turn(&mut self, step: isize, is_passing: bool, ui: &Ui) {
        let Some(index) = self.series.away(step) else {
            return;
        };
        let place = &self.series.files[index].0;
        let is_ready = |sheet: &Sheet| sheet.has_picture() || sheet.is_loading();
        let mut near = self.near.iter();
        let near = near.position(|sheet| sheet.place() == place && is_ready(sheet));
        let sheet = match near {
            Some(near) => {
                let mut sheet = self.near.swap_remove(near);
                sheet.look_at();
                sheet
            }
            None => {
                let wait = if is_passing { PAUSE } else { Duration::ZERO };
                self.series.open(index, wait)
            }
        };
        let left = std::mem::replace(&mut self.sheet, sheet);
        self.series.at = index;
        self.step = step;
        if left.has_picture() && !left.is_large() {
            self.near.push(left);
        }
        let around = [self.series.away(-1), self.series.away(1)];
        let around = around.map(|index| index.map(|index| &self.series.files[index].0));
        self.near
            .retain(|sheet| around.contains(&Some(sheet.place())));
        ui.ctx().request_repaint();
    }

    /// Reads the pictures around this one, but nothing else at the same time.
    fn look_ahead(&mut self, ui: &Ui) {
        for sheet in &mut self.near {
            sheet.poll(ui);
        }
        if self.sheet.is_loading() || self.near.iter().any(Sheet::is_loading) {
            return;
        }
        for index in [self.step, -self.step].map(|step| self.series.away(step)) {
            let Some(index) = index else { continue };
            let (place, entry) = &self.series.files[index];
            let is_known = self.near.iter().any(|sheet| sheet.place() == place);
            if !is_known && is_picture(entry) && entry.size <= AHEAD {
                let mut sheet = self.series.open(index, Duration::ZERO).ahead();
                sheet.load_picture(ui);
                self.near.push(sheet);
                return;
            }
        }
    }

    fn close(&self, acts: &mut Vec<Act>) {
        acts.push(Act::ClosePage);
        if self.series.at != self.first {
            acts.push(Act::Seen(self.sheet.place().clone()));
        }
    }

    /// Lets the editor take the place of the viewer.
    fn edit(&self, acts: &mut Vec<Act>) {
        self.close(acts);
        let (place, entry) = (self.sheet.place(), self.sheet.entry());
        acts.push(Act::OpenEditor(place.clone(), entry.clone()));
    }

    fn keys(&mut self, ui: &Ui, acts: &mut Vec<Act>) {
        if let Some(zoom) = zoom::keys(ui) {
            self.sheet.zoom(zoom, acts);
        }
        let is_typing = self.find.has_keyboard(ui) || self.go.has_keyboard(ui);
        let events = ui.input(|input| input.events.clone());
        for event in events {
            if matches!(event, Event::Copy) && !is_typing {
                self.sheet.copy(ui.ctx());
            }
            let Event::Key {
                key,
                pressed: true,
                repeat,
                modifiers,
                ..
            } = event
            else {
                continue;
            };
            let page = 20;
            match key {
                Key::Escape if self.find.close() || self.go.close() => {}
                Key::Escape | Key::F10 => self.close(acts),
                Key::F4 => self.edit(acts),
                Key::F if modifiers.command => self.open_find(),
                Key::G if modifiers.command => self.open_go(),
                Key::F3 => self.find_next(modifiers.shift, ui),
                _ if is_typing => {}
                Key::A if modifiers.command => self.sheet.select_all(),
                Key::ArrowLeft => self.turn(-1, repeat, ui),
                Key::ArrowRight => self.turn(1, repeat, ui),
                Key::Num1 => self.sheet.set_mode(Mode::Text),
                Key::Num2 => self.sheet.set_mode(Mode::Bytes),
                Key::Num3 => self.sheet.set_mode(Mode::Picture),
                Key::Num4 => self.sheet.set_mode(Mode::Document),
                Key::W => self.wrap ^= true,
                Key::ArrowUp => self.sheet.scroll(-1),
                Key::ArrowDown => self.sheet.scroll(1),
                Key::PageUp => self.sheet.scroll(-page),
                Key::PageDown | Key::Space => self.sheet.scroll(page),
                Key::Home => self.sheet.scroll(i64::MIN),
                Key::End => self.sheet.scroll(i64::MAX),
                _ => {}
            }
        }
    }

    fn open_find(&mut self) {
        if self.sheet.mode() == Some(Mode::Picture) {
            self.sheet.set_mode(Mode::Bytes);
        }
        self.go.close();
        self.find.open();
    }

    fn open_go(&mut self) {
        if self.sheet.mode() != Some(Mode::Picture) {
            self.find.close();
            self.go.open();
        }
    }

    fn find_next(&mut self, backwards: bool, ui: &Ui) {
        if !self.find.is_open() {
            return self.open_find();
        }
        if self.sheet.mode() == Some(Mode::Bytes) {
            if let Some(wanted) = self.find.bytes() {
                self.find.outcome = None;
                self.sheet.seek(wanted, backwards, ui.ctx());
            }
        } else if let Some(words) = self.find.words()
            && let Some(is_found) = self.sheet.find(words, backwards, ui.ctx())
        {
            self.find.outcome = (!is_found).then_some(Outcome::NotFound);
        }
    }

    /// Looks whether something was found in the background.
    fn poll_find(&mut self) {
        if !self.find.is_open() {
            self.sheet.stop_seeking();
        }
        match self.sheet.take_answer() {
            Some(Ok(false)) => self.find.outcome = Some(Outcome::NotFound),
            Some(Err(error)) => {
                self.find.outcome = Some(Outcome::Wrong(format::error(&error)));
            }
            _ => {}
        }
        self.find.is_searching = self.sheet.is_seeking();
    }

    fn arrows(&mut self, ui: &mut Ui) {
        if self.series.files.len() < 2 {
            return;
        }
        let arrows = [
            (-1, icon::CARET_LEFT, t().previous_file),
            (1, icon::CARET_RIGHT, t().next_file),
        ];
        for (step, glyph, title) in arrows {
            let is_possible = self.series.away(step).is_some();
            let button = ui.add_enabled_ui(is_possible, |ui| icon_button(ui, glyph, title, 28.0));
            if button.inner.clicked() {
                self.turn(step, false, ui);
            }
        }
    }

    fn title(&mut self, ui: &mut Ui, _acts: &mut Vec<Act>) {
        let color = palette(ui).accent_text;
        self.arrows(ui);
        ui.label(RichText::new(icon::EYE).size(18.0).color(color));
        let name = RichText::new(format::name(self.sheet.entry())).font(theme::semibold(14.0));
        ui.add(Label::new(name).truncate())
            .on_hover_text(format::location(self.sheet.place()));
    }

    fn options(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        for (mode, label) in self.sheet.modes() {
            let is_chosen = self.sheet.mode() == Some(mode);
            if ui.selectable_label(is_chosen, label).clicked() {
                self.sheet.set_mode(mode);
            }
        }
        ui.add_space(6.0);
        let Some(mode) = self.sheet.mode() else {
            return;
        };
        if mode == Mode::Picture {
            self.sheet.sizes(ui);
        } else {
            acts.extend(zoom::choose(ui).map(Act::ZoomTexts));
        }
        if mode == Mode::Text {
            self.sheet.syntaxes(ui);
        }
        if matches!(mode, Mode::Text | Mode::Document) {
            self.sheet.encodings(ui);
        }
        if mode == Mode::Text {
            ui.toggle_value(&mut self.wrap, t().wrap);
        }
    }

    fn buttons(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        if icon_button(ui, icon::MAGNIFYING_GLASS, t().find, 28.0).clicked() {
            self.open_find();
        }
        if icon_button(ui, icon::PENCIL_SIMPLE, t().cmd_edit, 28.0).clicked() {
            self.edit(acts);
        }
        if super::bars::close_button(ui) {
            self.close(acts);
        }
    }

    fn status(&self, ui: &mut Ui) {
        let mut facts = self.sheet.facts();
        let count = self.series.files.len();
        if count > 1 {
            facts.insert(0, format!("{} / {count}", self.series.at + 1));
        }
        let text = RichText::new(facts.join("  ·  ")).size(12.0);
        ui.horizontal_centered(|ui| {
            let color = palette(ui).dim;
            ui.add(Label::new(text.color(color)).truncate());
        });
    }
}

impl Page for Viewer {
    fn show(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        self.keys(ui, acts);
        self.sheet.poll(ui);
        if self.sheet.bytes_to_copy().is_some() || self.sheet.was_too_early() {
            // The user did not just pass by, so there can be a question about that now, or
            // more memory for it.
            self.sheet = self.series.open(self.series.at, Duration::ZERO);
        }
        self.poll_find();
        self.look_ahead(ui);
        let frame = |vertical: i8| Frame::new().inner_margin(Margin::symmetric(14, vertical));
        let state = (self.sheet.modes().len(), self.sheet.mode());
        let header = Header {
            title: Self::title,
            options: Self::options,
            buttons: Self::buttons,
        };
        header.show(ui, "viewer", state, self, acts);
        Panel::bottom("viewer-status")
            .exact_size(28.0)
            .frame(frame(2))
            .show_inside(ui, |ui| self.status(ui));
        if self.find.is_open() {
            Panel::top("viewer-find-bar")
                .exact_size(42.0)
                .frame(frame(6))
                .show_inside(ui, |ui| {
                    let is_bytes = self.sheet.mode() == Some(Mode::Bytes);
                    match self.find.show(ui, is_bytes) {
                        Some(Step::Previous) => self.find_next(true, ui),
                        Some(_) => self.find_next(false, ui),
                        None => {}
                    }
                });
        }
        if self.go.is_open() {
            Panel::top("viewer-go-bar")
                .exact_size(42.0)
                .frame(frame(6))
                .show_inside(ui, |ui| {
                    let label = match self.sheet.mode() {
                        Some(Mode::Bytes) => t().go_to_position,
                        _ => t().go_to_line,
                    };
                    if let Some(place) = self.go.show(ui, label)
                        && self.sheet.go_to(&place, ui.ctx())
                    {
                        self.go.close();
                    }
                });
        }
        egui::CentralPanel::default()
            .frame(frame(8))
            .show_inside(ui, |ui| self.sheet.body(ui, self.wrap, acts));
    }

    fn place(&self) -> Option<&Location> {
        Some(self.sheet.place())
    }

    fn doing(&self) -> Doing {
        self.sheet.doing()
    }

    fn is_idle(&self) -> bool {
        !self.sheet.is_busy() && !self.near.iter().any(Sheet::is_busy)
    }
}
