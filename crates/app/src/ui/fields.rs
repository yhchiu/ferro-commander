//! Fields for text with a menu.
//!
//! All fields of the program are shown by the functions here, so that a right click does
//! the same in all of them. The menu passes the keys of its entries on to the field, which
//! then does what it always does.

use super::bars::entry;
use crate::i18n::t;
use egui::{
    Context, DragValue, Event, Frame, Galley, Id, Key, KeyboardShortcut, Margin, Modifiers,
    PointerButton, Popup, Pos2, Response, TextEdit, Ui, ViewportCommand, WidgetInfo, WidgetType,
    containers::menu::{MenuState, is_in_menu},
    text::{CCursor, CCursorRange},
    text_edit::TextEditOutput,
};
use egui_phosphor::regular as icon;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    /// Can neither be read nor copied.
    Password,
    /// Can only be read and copied.
    ReadOnly,
}

/// A field for one or more lines, which gets the given id.
pub fn text(ui: &mut Ui, id: Id, edit: TextEdit) -> TextEditOutput {
    show(ui, id, edit, Kind::Text)
}

pub fn password(ui: &mut Ui, id: Id, edit: TextEdit) -> TextEditOutput {
    show(ui, id, edit.password(true), Kind::Password)
}

/// A text that can be selected, but looks like any other one.
pub fn read_only(ui: &mut Ui, id: Id, text: &str) -> Response {
    let color = ui.visuals().text_color();
    let mut shown = text;
    let edit = TextEdit::multiline(&mut shown)
        .frame(Frame::NONE)
        .margin(Margin::ZERO)
        .text_color(color)
        .desired_rows(1)
        .desired_width(f32::INFINITY);
    let response = show(ui, id, edit, Kind::ReadOnly).response.response;
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, text));
    if response.has_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
        // This is about the whole window.
        response.surrender_focus();
    }
    response
}

/// A field for a number, which can be dragged, too.
pub fn number(ui: &mut Ui, value: DragValue) -> Response {
    // It has no other name for itself.
    let id = ui.next_auto_id();
    let begun = begin(ui, id);
    let response = ui.add(value);
    let before = begun.end(ui);
    let is_edited = ui.memory(|memory| memory.has_focus(id));
    if is_edited {
        keep_selection(ui, &response, before, |_| true);
    } else if response.secondary_clicked() {
        // Like after a click with the other button. No number has more digits.
        response.request_focus();
        ui.data_mut(|data| data.remove::<String>(id));
        super::pane::select(ui, id, 0, 1000);
    }
    end(ui, &response, Kind::Text, true);
    response
}

fn show(ui: &mut Ui, id: Id, edit: TextEdit, kind: Kind) -> TextEditOutput {
    let begun = begin(ui, id);
    let output = edit.id(id).show(ui);
    let before = begun.end(ui);
    let response = &output.response.response;
    keep_selection(ui, response, before, |range| {
        is_selected_at(&output.galley, output.galley_pos, ui, range)
    });
    end(ui, response, kind, !output.galley.text().is_empty());
    output
}

/// The same for a field that is not one of egui. `show` returns whether there is a text, and
/// `is_selected` tells whether a part of it is where the pointer is.
pub fn around(
    ui: &mut Ui,
    id: Id,
    show: impl FnOnce(&mut Ui) -> (Response, bool),
    is_selected: impl FnOnce(Pos2, &Response, &CCursorRange) -> bool,
) -> Response {
    let begun = begin(ui, id);
    let (response, has_text) = show(ui);
    let before = begun.end(ui);
    let pointer = ui.input(|input| input.pointer.interact_pos());
    keep_selection(ui, &response, before, |range| {
        pointer.is_some_and(|pointer| is_selected(pointer, &response, range))
    });
    end(ui, &response, Kind::Text, has_text);
    response
}

/// The menu that is open. egui could only remember one of all menus, but some fields are in
/// a menu themselves.
#[derive(Clone, Copy, Default)]
struct OpenMenu {
    field: Option<Id>,
    place: Pos2,
    /// When it was shown for the last time.
    pass: u64,
}

impl OpenMenu {
    fn id() -> Id {
        Id::new("menu of a field")
    }

    fn get(context: &Context) -> Self {
        let last: Self = context
            .data(|data| data.get_temp(Self::id()))
            .unwrap_or_default();
        // The field may be gone.
        if last.pass + 1 < context.cumulative_pass_nr() {
            return Self::default();
        }
        last
    }

    fn set(self, context: &Context) {
        context.data_mut(|data| data.insert_temp(Self::id(), self));
    }

    fn is_of(self, field: Id) -> bool {
        self.field == Some(field)
    }
}

/// Whether a field has an open menu. It is not one of those that egui knows.
pub fn has_menu(context: &Context) -> bool {
    OpenMenu::get(context).field.is_some()
}

/// Has to be called before anything else looks at the keys. Escape closes only the menu
/// that is open, and a field with an open menu does not get any keys.
pub fn keys(context: &Context) {
    let is_field = has_menu(context);
    if !is_field && !Popup::is_any_open(context) {
        return;
    }
    let is_end = context.input_mut(|input| {
        let is_end = input.consume_key(Modifiers::NONE, Key::Escape);
        if is_field {
            let is_other = |event: &Event| {
                use Event::{Copy, Cut, Key, Paste, Text};
                !matches!(event, Key { .. } | Text(_) | Copy | Cut | Paste(_))
            };
            input.events.retain(is_other);
        }
        is_end
    });
    match (is_end, is_field) {
        // The field still needs to know that it had one.
        (true, true) => context.data_mut(|data| {
            data.insert_temp(OpenMenu::id(), true);
        }),
        (true, false) => Popup::close_all(context),
        _ => {}
    }
}

/// What was true before the field was shown.
struct Begun {
    selected: Option<CCursorRange>,
    has_event: bool,
}

/// Passes on what was chosen in the menu.
fn begin(ui: &Ui, id: Id) -> Begun {
    let selected = selected(ui, id);
    if OpenMenu::get(ui.ctx()).is_of(id) {
        keep_keyboard(ui, id);
    }
    let event = ui.data_mut(|data| data.remove_temp::<Option<Event>>(id.with("event")));
    let event = event.flatten();
    let has_event = event.is_some();
    ui.input_mut(|input| input.events.extend(event));
    Begun {
        selected,
        has_event,
    }
}

impl Begun {
    fn end(self, ui: &Ui) -> Option<CCursorRange> {
        // It is for nobody else.
        if self.has_event {
            ui.input_mut(|input| input.events.pop());
        }
        self.selected
    }
}

/// egui takes the keyboard away after every click elsewhere, even in the menu.
fn keep_keyboard(ui: &Ui, id: Id) {
    ui.memory_mut(|memory| {
        if memory.focused().is_none() {
            memory.request_focus(id);
        }
    });
}

fn selected(ui: &Ui, id: Id) -> Option<CCursorRange> {
    TextEdit::load_state(ui.ctx(), id)?.cursor.char_range()
}

/// egui moves the cursor with every button of the mouse. A right click into the selection
/// is about that, and it never selects something else.
fn keep_selection(
    ui: &Ui,
    response: &Response,
    before: Option<CCursorRange>,
    is_selected: impl FnOnce(&CCursorRange) -> bool,
) {
    let (is_new, is_held) = ui.input(|input| {
        let pointer = &input.pointer;
        let button = PointerButton::Secondary;
        (pointer.button_pressed(button), pointer.button_down(button))
    });
    let is_here = response.contains_pointer() || response.dragged_by(PointerButton::Secondary);
    let Some(before) = before else { return };
    let is_kept = if is_new {
        !before.is_empty() && is_selected(&before)
    } else {
        is_held
    };
    if !is_here || !is_kept {
        return;
    }
    if let Some(mut state) = TextEdit::load_state(ui.ctx(), response.id) {
        state.cursor.set_char_range(Some(before));
        state.store(ui.ctx(), response.id);
    }
}

fn is_selected_at(galley: &Galley, place: Pos2, ui: &Ui, range: &CCursorRange) -> bool {
    let Some(pointer) = ui.input(|input| input.pointer.interact_pos()) else {
        return false;
    };
    let CCursor { index, .. } = galley.cursor_from_pos(pointer - place);
    let range = range.as_sorted_char_range();
    (range.start..=range.end).contains(&index)
}

fn end(ui: &Ui, response: &Response, kind: Kind, has_text: bool) {
    let id = response.id;
    let last = OpenMenu::get(ui.ctx());
    let was_open = last.is_of(id);
    // Escape was pressed.
    let is_end = was_open && ui.data_mut(|data| data.remove_temp(OpenMenu::id()) == Some(true));
    let mut place = last.place;
    let mut is_open = was_open && !is_end;
    if response.secondary_clicked() {
        place = response.interact_pointer_pos().unwrap_or_default();
        is_open = true;
    }
    if !was_open && !is_open {
        return;
    }
    let mut chosen = None;
    let menu_id = id.with("menu");
    Popup::menu(response)
        .id(menu_id)
        .at_position(place)
        .open_bool(&mut is_open)
        .show(|ui| {
            let has_selection = selected(ui, id).is_some_and(|range| !range.is_empty());
            chosen = menu(ui, kind, has_selection, has_text);
        });
    let open = OpenMenu {
        field: is_open.then_some(id),
        place,
        pass: ui.ctx().cumulative_pass_nr(),
    };
    open.set(ui.ctx());
    if is_in_menu(ui) {
        // A click into this menu does not close the one around the field.
        MenuState::from_ui(ui, |state, _| state.open_item = Some(menu_id));
    }
    keep_keyboard(ui, id);
    match chosen {
        // Only the system knows what is in the clipboard. It arrives like after the keys.
        Some(Event::Paste(_)) => ui.ctx().send_viewport_cmd(ViewportCommand::RequestPaste),
        Some(event) => ui.data_mut(|data| {
            data.insert_temp(id.with("event"), Some(event));
        }),
        None => {}
    }
    if is_open != was_open {
        ui.ctx().request_repaint();
    }
}

/// Returns what the field gets.
fn menu(ui: &mut Ui, kind: Kind, has_selection: bool, has_text: bool) -> Option<Event> {
    let can_change = kind != Kind::ReadOnly;
    let can_copy = kind != Kind::Password && has_selection;
    let mut chosen = None;
    ui.spacing_mut().item_spacing.y = 2.0;
    let mut item = |ui: &mut Ui, look: (&str, &str), keys, is_possible: bool, event: Event| {
        let (symbol, title) = look;
        let (modifiers, key) = keys;
        let keys = ui
            .ctx()
            .format_shortcut(&KeyboardShortcut::new(modifiers, key));
        let shown = ui.add_enabled_ui(is_possible, |ui| entry(ui, symbol, title, &keys));
        if shown.inner.clicked() {
            chosen = Some(event);
        }
    };
    let press = |modifiers: Modifiers, key: Key| Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    let (ctrl, none) = (Modifiers::COMMAND, Modifiers::NONE);
    if can_change {
        let look = (icon::SCISSORS, t().text_cut);
        item(ui, look, (ctrl, Key::X), can_copy, Event::Cut);
    }
    let look = (icon::COPY, t().text_copy);
    item(ui, look, (ctrl, Key::C), can_copy, Event::Copy);
    if can_change {
        let look = (icon::CLIPBOARD_TEXT, t().text_paste);
        let event = Event::Paste(String::new());
        item(ui, look, (ctrl, Key::V), true, event);
        let look = (icon::BACKSPACE, t().delete);
        let event = press(none, Key::Delete);
        item(ui, look, (none, Key::Delete), has_selection, event);
    }
    ui.separator();
    let look = (icon::SELECTION_ALL, t().text_select_all);
    item(ui, look, (ctrl, Key::A), has_text, press(ctrl, Key::A));
    chosen
}
