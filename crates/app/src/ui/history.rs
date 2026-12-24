//! Lists where the user has been.

use super::{
    dialogs::{Choice, buttons, field, window},
    line, primary_button, text_width,
};
use crate::{
    app::Act,
    i18n::t,
    theme::{self, palette},
    visits::Visit,
};
use egui::{
    Align, Context, FontId, Id, Key, Modifiers, Rect, Response, ScrollArea, Sense, Ui, WidgetInfo,
    WidgetType, vec2,
};
use egui_phosphor::regular as icon;

const ROW: f32 = 28.0;

pub struct History {
    visits: Vec<Row>,
    /// Words to look for.
    text: String,
    /// Index in what is shown.
    cursor: usize,
    /// The cursor moved and must be visible.
    reveal: bool,
    /// Whether the list is there again next time.
    keep: bool,
}

struct Row {
    visit: Visit,
    name: String,
    folder: String,
    /// Everything in small letters.
    words: String,
}

impl History {
    pub fn new(visits: Vec<Visit>, keep: bool) -> Self {
        let rows = visits.into_iter().map(|visit| {
            let (name, folder) = visit.words();
            Row {
                words: format!("{folder} {name}").to_lowercase(),
                visit,
                name,
                folder,
            }
        });
        Self {
            visits: rows.collect(),
            text: String::new(),
            cursor: 0,
            reveal: false,
            keep,
        }
    }

    pub fn show(&mut self, context: &Context, id: Id, is_new: bool, acts: &mut Vec<Act>) -> bool {
        let words = self.text.to_lowercase();
        let has_all = |row: &&Row| {
            words
                .split_whitespace()
                .all(|word| row.words.contains(word))
        };
        let visits = std::mem::take(&mut self.visits);
        let shown: Vec<_> = visits.iter().filter(has_all).collect();
        let choice = window(context, id, 620.0, t().cmd_history, |ui| {
            self.content(ui, id, is_new, &shown, acts)
        });
        if choice == Some(Choice::Go)
            && let Some(row) = shown.get(self.cursor)
        {
            acts.push(Act::Revisit(row.visit.clone()));
        }
        self.visits = visits;
        choice.is_none()
    }

    fn content(
        &mut self,
        ui: &mut Ui,
        id: Id,
        is_new: bool,
        shown: &[&Row],
        acts: &mut Vec<Act>,
    ) -> Option<Choice> {
        let step = |ui: &Ui, key| ui.input_mut(|input| input.consume_key(Modifiers::NONE, key));
        for (key, by) in [
            (Key::ArrowDown, 1),
            (Key::ArrowUp, -1),
            (Key::PageDown, 9),
            (Key::PageUp, -9),
        ] {
            if step(ui, key) {
                let last = shown.len().saturating_sub(1);
                self.cursor = self.cursor.saturating_add_signed(by).min(last);
                self.reveal = true;
            }
        }
        let before = self.text.clone();
        let label = t().history_words;
        let submitted = field(ui, id.with("text"), label, &mut self.text, is_new, None);
        if self.text != before {
            self.cursor = 0;
            self.reveal = true;
        }
        let mut choice = self.list(ui, id, shown);
        if ui.checkbox(&mut self.keep, t().keep_history).changed() {
            acts.push(Act::KeepHistory(self.keep));
        }
        let is_possible = shown.get(self.cursor).is_some();
        buttons(ui, |ui| {
            let go = ui.add_enabled_ui(is_possible, |ui| primary_button(ui, t().menu_go, false));
            if go.inner.clicked() || (is_possible && submitted) {
                choice = Some(Choice::Go);
            }
            if ui.button(t().cancel).clicked() {
                choice = Some(Choice::Leave);
            }
            if ui.button(t().clear_history).clicked() {
                acts.push(Act::ForgetVisits);
                choice = Some(Choice::Leave);
            }
        });
        choice
    }

    fn list(&mut self, ui: &mut Ui, id: Id, shown: &[&Row]) -> Option<Choice> {
        let height = 10.0 * ROW;
        if shown.is_empty() {
            let size = vec2(ui.available_width(), height);
            let (area, _) = ui.allocate_exact_size(size, Sense::hover());
            let font = FontId::proportional(13.0);
            let color = palette(ui).dim;
            line(ui, area, t().nothing_found, font, color, Align::Center);
            return None;
        }
        let mut choice = None;
        ui.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::vertical()
            .id_salt(id.with("visits"))
            .max_height(height)
            .min_scrolled_height(height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (index, row) in shown.iter().enumerate() {
                    let response = show_row(ui, row, index == self.cursor);
                    if response.clicked() {
                        self.cursor = index;
                    }
                    if response.double_clicked() {
                        choice = Some(Choice::Go);
                    }
                    if self.reveal && index == self.cursor {
                        response.scroll_to_me(None);
                    }
                }
            });
        self.reveal = false;
        ui.spacing_mut().item_spacing.y = 10.0;
        choice
    }
}

fn show_row(ui: &mut Ui, row: &Row, is_chosen: bool) -> Response {
    let p = palette(ui);
    let size = vec2(ui.available_width(), ROW);
    let (area, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| {
        WidgetInfo::selected(WidgetType::SelectableLabel, true, is_chosen, &row.name)
    });
    if is_chosen || response.hovered() {
        let fill = if is_chosen { p.accent_fill() } else { p.hover };
        let round = theme::RADIUS as f32;
        ui.painter().rect_filled(area, round, fill);
    }
    let area = area.shrink2(vec2(10.0, 0.0));
    let symbol = match (row.visit.is_file, row.visit.server.is_empty()) {
        (true, _) => icon::FILE_TEXT,
        (false, true) => icon::FOLDER_SIMPLE,
        (false, false) => icon::HARD_DRIVES,
    };
    let font = FontId::proportional(15.0);
    let place = Rect::from_min_size(area.min, vec2(18.0, ROW));
    line(ui, place, symbol, font, p.dim, Align::Center);
    let area = area.with_min_x(area.left() + 26.0);
    let color = if is_chosen { p.accent_text } else { p.text };
    let font = FontId::proportional(13.5);
    // Long names leave some room for the folder.
    let folder = FontId::proportional(12.0);
    let width = text_width(ui, &row.folder, folder.clone());
    let most = area.width() - (width + 12.0).min(area.width() / 2.0);
    let name = area.with_max_x(area.left() + most);
    let name = line(ui, name, &row.name, font, color, Align::Min);
    let rest = area.with_min_x(name.right() + 12.0);
    line(ui, rest, &row.folder, folder, p.dim, Align::Max);
    response.on_hover_text(match row.folder.as_str() {
        "" => row.name.clone(),
        folder => format!("{folder}\n{}", row.name),
    })
}
