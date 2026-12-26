//! A list to choose a font from, which can be narrowed by typing.

use super::{fields, name_list, note};
use crate::{
    fonts::{Choice, Family, Fonts, Purpose},
    i18n::{fill, t},
    theme::palette,
};
use egui::{
    Button, ComboBox, FontId, Id, Key, Margin, Modifiers, PopupCloseBehavior, RichText, ScrollArea,
    TextEdit, Ui, WidgetInfo, WidgetType, vec2,
};

const ROW: f32 = 26.0;

/// What the list keeps while it is open.
#[derive(Clone, Default)]
struct Search {
    text: String,
    cursor: usize,
    /// Whether the list has to scroll to the cursor.
    reveal: bool,
}

/// A labelled choice of a font. `ours` is the name of the one that is part of the program.
pub fn show(
    ui: &mut Ui,
    id: Id,
    label: &str,
    ours: &str,
    purpose: Purpose,
    choice: &mut Option<Choice>,
    fonts: &Fonts,
) {
    let is_chinese = t().code == "zh-TW";
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        note(ui, label);
        let ours = fill(t().our_font, &[&ours]);
        let families = fonts.families().unwrap_or_default();
        let title = choice.as_ref().map_or(&*ours, |choice| {
            let mut families = families.iter();
            let family = families.find(|family| family.name() == choice.family);
            family.map_or(&*choice.family, |family| family.title(is_chinese))
        });
        let title = title.to_owned();
        let shown = ComboBox::from_id_salt(id)
            .selected_text(&title)
            .width(ui.available_width())
            .height(340.0)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show_ui(ui, |ui| match fonts.families() {
                Some(families) => {
                    let families = families.iter();
                    let suitable: Vec<_> = families.filter(|f| f.suits(purpose)).collect();
                    list(ui, id, &ours, &suitable, is_chinese, choice);
                }
                None => _ = ui.spinner(),
            });
        name_list(&shown.response, label, &title);
        if shown.inner.is_none() {
            ui.data_mut(|data| data.remove_temp::<Search>(id));
        }
        if fonts.is_missing(purpose) {
            let text = RichText::new(t().font_is_missing).size(12.5);
            ui.label(text.color(palette(ui).warning));
        }
        let font = match purpose {
            Purpose::Interface => FontId::proportional(14.0),
            Purpose::Texts => FontId::monospace(14.0),
        };
        ui.label(RichText::new(t().font_sample).font(font));
    });
}

fn list(
    ui: &mut Ui,
    id: Id,
    ours: &str,
    families: &[&Family],
    is_chinese: bool,
    choice: &mut Option<Choice>,
) {
    let search = ui.data(|data| data.get_temp::<Search>(id));
    let is_new = search.is_none();
    let mut search = search.unwrap_or_else(|| {
        // It begins at the one that is in use.
        let name = |family: &&Family| Some(family.name()) == choice.as_ref().map(|c| &*c.family);
        Search {
            cursor: families.iter().position(name).map_or(0, |at| at + 1),
            reveal: true,
            ..Default::default()
        }
    });
    let press = |key| ui.input_mut(|input| input.consume_key(Modifiers::NONE, key));
    let steps = [
        (Key::ArrowDown, 1),
        (Key::ArrowUp, -1),
        (Key::PageDown, 10),
        (Key::PageUp, -10),
    ];
    let steps: isize = steps
        .into_iter()
        .filter(|(key, _)| press(*key))
        .map(|(_, by)| by)
        .sum();
    // The same key can have opened the list.
    let is_chosen = press(Key::Enter) && !is_new;

    let before = search.text.clone();
    let edit = TextEdit::singleline(&mut search.text)
        .hint_text(t().search_fonts)
        .margin(Margin::symmetric(8, 5))
        .desired_width(f32::INFINITY);
    let field = fields::text(ui, id.with("words"), edit).response.response;
    field.widget_info(|| WidgetInfo::labeled(WidgetType::TextEdit, true, t().search_fonts));
    if is_new {
        field.request_focus();
    }
    let words = search.text.trim().to_lowercase();
    // The first one is ours.
    let mut shown: Vec<Option<&Family>> = Vec::with_capacity(families.len() + 1);
    shown.extend(ours.to_lowercase().contains(&words).then_some(None));
    let like = families.iter().filter(|family| family.is_like(&words));
    shown.extend(like.map(|family| Some(*family)));
    if search.text != before {
        (search.cursor, search.reveal) = (0, true);
    }
    let last = shown.len().saturating_sub(1);
    search.cursor = search.cursor.saturating_add_signed(steps).min(last);
    search.reveal |= steps != 0;

    let mut clicked = is_chosen.then_some(search.cursor);
    if shown.is_empty() {
        note(ui, t().not_found);
    }
    let mut area = ScrollArea::vertical()
        .max_height(10.0 * ROW)
        .auto_shrink([false, true]);
    if std::mem::take(&mut search.reveal) {
        // The cursor is in the middle, if there are enough above and below.
        area = area.vertical_scroll_offset((search.cursor as f32 - 4.5).max(0.0) * ROW);
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    area.show_rows(ui, ROW, shown.len(), |ui, rows| {
        for index in rows {
            let title = shown[index].map_or(ours, |family| family.title(is_chinese));
            let button = Button::selectable(index == search.cursor, title);
            let button = button.min_size(vec2(0.0, ROW)).truncate();
            if ui.add(button).clicked() {
                clicked = Some(index);
            }
        }
    });
    if let Some(family) = clicked.and_then(|index| shown.get(index)) {
        *choice = family.map(Family::choice);
        ui.close();
    }
    ui.data_mut(|data| data.insert_temp(id, search));
}
