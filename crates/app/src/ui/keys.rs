//! Everything the keyboard can do. The user can change it here.

use super::{
    bars,
    dialogs::{Choice, field, plain_buttons, window},
    icon_button, line, note, primary_button, text_width,
};
use crate::{
    app::Act,
    i18n::{fill, t},
    keys::{Changes, Command, Keymap, Keys, change},
    theme::{self, palette},
};
use egui::gui_zoom::kb_shortcuts::{ZOOM_IN, ZOOM_OUT, ZOOM_RESET};
use egui::{
    Align, Context, CornerRadius, Event, EventFilter, FontId, Frame, Id, Key, Layout, Margin,
    Modifiers, Rect, Response, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder,
    Vec2, WidgetInfo, WidgetType, vec2,
};
use egui_phosphor::regular as icon;

const ROW: f32 = 30.0;

/// What the window remembers while it is open.
#[derive(Default)]
pub struct KeyList {
    /// Words to look for.
    text: String,
    recording: Option<Recording>,
    question: Option<Question>,
    /// The changes before all of them were taken back.
    before: Option<Changes>,
}

/// The next keys that the user presses are for this command.
struct Recording {
    command: Command,
    /// Which of its keys they replace. One too many adds some.
    index: usize,
    is_new: bool,
    /// Whether something was pressed that cannot be used.
    is_refused: bool,
}

/// Asks whether a command gets keys that others have.
struct Question {
    command: Command,
    keys: Vec<Keys>,
    taken: Vec<(Keys, Command)>,
    is_new: bool,
}

/// All commands, every one once, by their menus.
fn groups() -> Vec<(&'static str, Vec<Command>)> {
    let mut seen = Vec::new();
    let mut groups = Vec::new();
    let menus = bars::menus().into_iter();
    let menus = menus.map(|(_, title, items)| (title, items.iter().copied().flatten().collect()));
    let program = (t().menu_program, bars::PROGRAM.to_vec());
    for (title, mut commands) in menus.chain([program]) {
        commands.retain(|command| {
            let is_new = !seen.contains(command);
            seen.push(*command);
            is_new
        });
        groups.push((title, commands));
    }
    groups
}

impl KeyList {
    /// Draws the window. Returns whether it stays.
    pub fn show(
        &mut self,
        context: &Context,
        id: Id,
        is_new: bool,
        before: &Changes,
        acts: &mut Vec<Act>,
    ) -> bool {
        let mut changes = before.clone();
        let map = Keymap::installed(context);
        self.record(context, &map, &mut changes);
        let choice = window(context, id, 580.0, t().cmd_keys, |ui| {
            field(
                ui,
                id.with("text"),
                t().find_command,
                &mut self.text,
                is_new,
                None,
            );
            let height = ui.ctx().content_rect().height() - 290.0;
            ScrollArea::vertical()
                .max_height(height)
                .min_scrolled_height(height)
                .auto_shrink(false)
                .show(ui, |ui| self.list(ui, id, &map, &mut changes));
            self.footer(ui, &mut changes)
        });
        if changes != *before {
            acts.push(Act::ChangeKeys(changes));
        }
        choice.is_none()
    }

    /// Takes the keys that the user presses, if they are waited for.
    fn record(&mut self, context: &Context, map: &Keymap, changes: &mut Changes) {
        let escape = |context: &Context| {
            context.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
        };
        if self.question.is_some() && escape(context) {
            self.question = None;
        }
        let Some(recording) = &mut self.recording else {
            return;
        };
        if escape(context) {
            self.recording = None;
            return;
        }
        let pressed: Vec<Keys> = context.input_mut(|input| {
            let held = input.modifiers;
            let mut pressed = Vec::new();
            input.events.retain(|event| {
                // Ctrl+V only comes to light in the end if nothing can be pasted.
                let is_paste = matches!(event, Event::Key { key: Key::V, pressed: false, modifiers, .. }
                    if modifiers.command);
                let paste = is_paste.then_some(Keys::Press(Modifiers::COMMAND, Key::V));
                let keys = Keys::of(event, held).or(paste);
                pressed.extend(keys);
                keys.is_none()
            });
            pressed
        });
        let Some(&keys) = pressed.iter().find(|keys| keys.is_possible()) else {
            recording.is_refused |= !pressed.is_empty();
            return;
        };
        let (command, index) = (recording.command, recording.index);
        self.recording = None;
        let mut wanted: Vec<_> = map.keys(command).collect();
        if wanted.contains(&keys) {
            return;
        }
        match wanted.get_mut(index) {
            Some(old) => *old = keys,
            None => wanted.push(keys),
        }
        self.give(command, wanted, map, changes);
    }

    /// Gives a command these keys, or asks first if others have them.
    fn give(&mut self, command: Command, keys: Vec<Keys>, map: &Keymap, changes: &mut Changes) {
        self.before = None;
        let taken = map.taken(command, &keys);
        if taken.is_empty() {
            self.question = None;
            change(changes, command, &keys);
        } else {
            self.question = Some(Question {
                command,
                keys,
                taken,
                is_new: true,
            });
        }
    }

    fn list(&mut self, ui: &mut Ui, id: Id, map: &Keymap, changes: &mut Changes) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let wanted = self.text.trim().to_lowercase();
        let context = ui.ctx().clone();
        let fits = |command: &Command| {
            let mut texts = vec![command.title().to_lowercase()];
            texts.extend(
                map.keys(*command)
                    .map(|keys| keys.show(&context).to_lowercase()),
            );
            texts.iter().any(|text| text.contains(&wanted))
        };
        let mut is_first = true;
        for (title, mut commands) in groups() {
            commands.retain(fits);
            if commands.is_empty() {
                continue;
            }
            if !std::mem::take(&mut is_first) {
                ui.add_space(14.0);
            }
            heading(ui, title);
            for command in commands {
                self.row(ui, id.with(command), command, map, changes);
            }
        }
        let fixed = fixed_keys(&context);
        let fixed = fixed.iter().filter(|(title, keys)| {
            let mut texts = keys.iter().map(String::as_str).chain([*title]);
            texts.any(|text| text.to_lowercase().contains(&wanted))
        });
        for (index, (title, keys)) in fixed.enumerate() {
            if index == 0 {
                if !std::mem::take(&mut is_first) {
                    ui.add_space(14.0);
                }
                heading(ui, t().fixed_keys);
            }
            fixed_row(ui, title, keys);
        }
        if is_first {
            note(ui, t().nothing_found);
        }
    }

    fn row(&mut self, ui: &mut Ui, id: Id, command: Command, map: &Keymap, changes: &mut Changes) {
        let p = palette(ui);
        let title = command.title();
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
        let is_hovered = ui.rect_contains_pointer(area);
        let recording = self.recording.as_ref();
        let recorded = recording.filter(|recording| recording.command == command);
        let recorded = recorded.map(|recording| recording.index);
        if is_hovered || recorded.is_some() {
            let radius = CornerRadius::same(theme::RADIUS);
            ui.painter().rect_filled(area, radius, p.hover);
        }
        let layout = Layout::right_to_left(Align::Center);
        let inner = area.shrink2(vec2(8.0, 0.0));
        let mut ui_right = ui.new_child(UiBuilder::new().max_rect(inner).layout(layout));
        ui_right.spacing_mut().item_spacing.x = 6.0;
        let keys: Vec<_> = map.keys(command).collect();
        let mut wish = None;

        // From right to left
        if recorded == Some(keys.len()) {
            self.recorder(&mut ui_right, id, None, &mut wish);
        } else {
            let label = fill(t().add_keys, &[&title]);
            if add_button(&mut ui_right, &label, is_hovered) {
                self.start(command, keys.len());
            }
        }
        if changes.contains_key(command.name()) {
            let label = fill(t().restore_keys, &[&title]);
            let symbol = icon::ARROW_COUNTER_CLOCKWISE;
            if icon_button(&mut ui_right, symbol, &label, 24.0).clicked() {
                wish = Some(command.usual_keys());
            }
        }
        for (index, shown) in keys.iter().enumerate().rev() {
            let text = shown.show(ui.ctx());
            if recorded == Some(index) {
                let mut rest = keys.clone();
                rest.remove(index);
                self.recorder(&mut ui_right, id, Some((&text, rest)), &mut wish);
            } else if chip(&mut ui_right, &text) {
                self.start(command, index);
            }
        }
        let place = inner.with_max_x(ui_right.min_rect().left() - 8.0);
        line(
            ui,
            place,
            title,
            FontId::proportional(13.5),
            p.text,
            Align::Min,
        );

        if let Some(keys) = wish {
            self.recording = None;
            self.give(command, keys, map, changes);
        }
        let is_refused =
            |recording: &Recording| recording.is_refused && recording.command == command;
        if self.recording.as_ref().is_some_and(is_refused) {
            below(ui, |ui| note(ui, t().keys_are_needed));
        }
        let question = self.question.as_ref();
        if question.is_some_and(|question| question.command == command) {
            self.question(ui, changes);
        }
    }

    fn start(&mut self, command: Command, index: usize) {
        self.question = None;
        self.recording = Some(Recording {
            command,
            index,
            is_new: true,
            is_refused: false,
        });
    }

    /// Waits for keys. `old` are those that they replace, and what stays without
    /// them.
    fn recorder(
        &mut self,
        ui: &mut Ui,
        id: Id,
        old: Option<(&str, Vec<Keys>)>,
        wish: &mut Option<Vec<Keys>>,
    ) {
        let p = palette(ui);
        let mut is_over = icon_button(ui, icon::X, t().cancel, 24.0).clicked();
        if let Some((text, rest)) = old {
            let label = fill(t().remove_keys, &[&text]);
            if icon_button(ui, icon::TRASH, &label, 24.0).clicked() {
                *wish = Some(rest);
                is_over = true;
            }
        }
        let held = ui.input(|input| input.modifiers);
        let text = if held.any() {
            let names = egui::ModifierNames::NAMES;
            format!("{}+…", names.format(&held, cfg!(target_os = "macos")))
        } else {
            t().press_keys.to_owned()
        };
        let font = FontId::proportional(12.5);
        // It does not become narrower while keys are held.
        let width = text_width(ui, t().press_keys, font.clone()) + 20.0;
        let (_, area) = ui.allocate_space(vec2(width, 22.0));
        let response = ui.interact(area, id.with("recorder"), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &text));
        let stroke = Stroke::new(1.5_f32, p.accent);
        let radius = CornerRadius::same(theme::RADIUS);
        let painter = ui.painter();
        painter.rect(area, radius, p.accent_fill(), stroke, StrokeKind::Inside);
        line(ui, area, &text, font, p.accent_text, Align::Center);

        let recording = self.recording.as_mut();
        if recording.is_some_and(|recording| std::mem::take(&mut recording.is_new)) {
            response.request_focus();
        } else if is_over || response.clicked_elsewhere() || !response.has_focus() {
            self.recording = None;
        }
        // Otherwise some keys go to another widget.
        let filter = EventFilter {
            tab: true,
            horizontal_arrows: true,
            vertical_arrows: true,
            escape: true,
        };
        ui.memory_mut(|memory| memory.set_focus_lock_filter(response.id, filter));
    }

    fn question(&mut self, ui: &mut Ui, changes: &mut Changes) {
        let Some(question) = &mut self.question else {
            return;
        };
        let mut is_over = false;
        below(ui, |ui| {
            for (keys, owner) in &question.taken {
                let text = fill(t().keys_are_taken, &[&keys.show(ui.ctx()), &owner.title()]);
                ui.label(text);
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let take = primary_button(ui, t().take_keys, false);
                if std::mem::take(&mut question.is_new) {
                    take.request_focus();
                    take.scroll_to_me(None);
                }
                if take.clicked() {
                    change(changes, question.command, &question.keys);
                    is_over = true;
                }
                is_over |= ui.button(t().cancel).clicked();
            });
        });
        if is_over {
            self.question = None;
        }
    }

    fn footer(&mut self, ui: &mut Ui, changes: &mut Changes) -> Option<Choice> {
        plain_buttons(ui, |ui| {
            let choice = ui.button(t().close).clicked().then_some(Choice::Leave);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                if !changes.is_empty() {
                    if ui.button(t().restore_all_keys).clicked() {
                        self.before = Some(std::mem::take(changes));
                        (self.recording, self.question) = (None, None);
                    }
                } else if self.before.is_some()
                    && ui.button(t().undo_restoring).clicked()
                    && let Some(before) = self.before.take()
                {
                    *changes = before;
                }
            });
            choice
        })
    }
}

/// Something that belongs to the row above it.
fn below<T>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> T) {
    let margin = Margin {
        left: 20,
        right: 8,
        top: 4,
        bottom: 10,
    };
    Frame::new().inner_margin(margin).show(ui, |ui| {
        ui.set_width(ui.available_width());
        content(ui)
    });
}

/// Keys that can be changed. Returns whether they were clicked.
fn chip(ui: &mut Ui, keys: &str) -> bool {
    let response = keys_in_frame(ui, keys, Sense::click());
    response.on_hover_text(t().change_keys).clicked()
}

fn keys_in_frame(ui: &mut Ui, keys: &str, sense: Sense) -> Response {
    let p = palette(ui);
    let font = FontId::monospace(12.0);
    let width = text_width(ui, keys, font.clone()) + 16.0;
    let (area, response) = ui.allocate_exact_size(vec2(width.max(24.0), 22.0), sense);
    let can_change = sense.senses_click();
    let kind = if can_change {
        WidgetType::Button
    } else {
        WidgetType::Label
    };
    response.widget_info(|| WidgetInfo::labeled(kind, true, keys));
    let is_active = response.hovered() || response.has_focus();
    let color = if is_active { p.accent } else { p.border };
    let radius = CornerRadius::same(theme::RADIUS - 2);
    let stroke = Stroke::new(1.0_f32, color);
    let painter = ui.painter();
    painter.rect(area, radius, p.surface, stroke, StrokeKind::Inside);
    line(ui, area, keys, font, p.dim, Align::Center);
    response
}

fn heading(ui: &mut Ui, title: &str) {
    let title = RichText::new(title).font(theme::semibold(13.0));
    ui.label(title.color(palette(ui).accent_text));
    ui.add_space(4.0);
}

/// What nobody can change, since other programs have the same.
fn fixed_keys(context: &Context) -> [(&'static str, Vec<String>); 2] {
    let shortcuts = [ZOOM_IN, ZOOM_OUT, ZOOM_RESET];
    let keys = shortcuts
        .map(|keys| context.format_shortcut(&keys))
        .to_vec();
    let control = context.format_modifiers(Modifiers::COMMAND);
    let wheel = fill(t().with_wheel, &[&control]);
    let all = keys.iter().cloned().chain([wheel]).collect();
    [(t().keys_for_zoom, keys), (t().keys_for_text_zoom, all)]
}

fn fixed_row(ui: &mut Ui, title: &str, keys: &[String]) {
    let size = vec2(ui.available_width(), ROW);
    let (area, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, title));
    let inner = area.shrink2(vec2(8.0, 0.0));
    let layout = Layout::right_to_left(Align::Center);
    let mut ui_right = ui.new_child(UiBuilder::new().max_rect(inner).layout(layout));
    ui_right.spacing_mut().item_spacing.x = 6.0;
    // As far to the left as those that have a button beside them.
    ui_right.add_space(30.0);
    for keys in keys.iter().rev() {
        keys_in_frame(&mut ui_right, keys, Sense::hover());
    }
    let place = inner.with_max_x(ui_right.min_rect().left() - 8.0);
    let font = FontId::proportional(13.5);
    line(ui, place, title, font, palette(ui).text, Align::Min);
}

/// It is only visible where the mouse or the keyboard is, since there is one for
/// every command.
fn add_button(ui: &mut Ui, label: &str, is_visible: bool) -> bool {
    let p = palette(ui);
    let (area, response) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    let is_active = response.hovered() || response.has_focus();
    if is_visible || is_active {
        let color = if is_active { p.accent_text } else { p.dim };
        let area = Rect::from_center_size(area.center(), Vec2::splat(24.0));
        line(
            ui,
            area,
            icon::PLUS,
            FontId::proportional(14.0),
            color,
            Align::Center,
        );
    }
    response.on_hover_text(label).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_is_there_once() {
        let mut listed: Vec<_> = groups().into_iter().flat_map(|(_, group)| group).collect();
        let mut all = Command::ALL.to_vec();
        listed.sort_by_key(|command| command.name());
        all.sort_by_key(|command| command.name());
        assert_eq!(listed, all);
    }
}
