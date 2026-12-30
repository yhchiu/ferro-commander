//! A second click on the name of an item, which changes the name as in Explorer.

use super::list_id;
use crate::{
    app::Act,
    keys::Command,
    tab::{Row, Tab},
};
use egui::{Event, Id, PointerButton, Pos2, Rect, Response, Ui};
use std::time::Duration;

/// A click just after the window has come to the front was meant for the window.
const ARRIVAL: f64 = 0.3;

/// A name that changes soon if nothing else happens.
pub struct Again {
    /// The item, see [`crate::source::Item::key`].
    key: String,
    since: f64,
}

/// What was going on when the button went down.
#[derive(Clone, Copy, Default)]
struct Press {
    /// When the window came to the front.
    arrived: Option<f64>,
    /// Whether the list had the keyboard. The press itself already takes it away.
    had_keyboard: bool,
    /// Whether the user was in this list, so that a click can be about an item.
    is_here: bool,
}

fn id(side: usize) -> Id {
    Id::new(("second click", side))
}

/// Has to see all frames. `is_ready` says whether a click means the list at all.
pub fn watch(ui: &Ui, side: usize, is_ready: bool) {
    let mut press: Press = ui.data(|data| data.get_temp(id(side)).unwrap_or_default());
    ui.input(|input| {
        // Some may already have been used.
        for event in &input.raw.events {
            match event {
                Event::WindowFocused(true) => press.arrived = Some(input.time),
                Event::PointerButton { pressed: true, .. } => {
                    let is_new = |arrived| input.time - arrived < ARRIVAL;
                    let is_new = !input.raw.focused || press.arrived.is_some_and(is_new);
                    press.is_here = is_ready && press.had_keyboard && !is_new;
                }
                _ => {}
            }
        }
    });
    press.had_keyboard = ui.memory(|memory| memory.has_focus(list_id(side)));
    ui.data_mut(|data| data.insert_temp(id(side), press));
}

/// Whether a click on an item is a second one on its name. The list must not know of the click
/// yet.
pub fn is_meant(
    ui: &Ui,
    side: usize,
    tab: &Tab,
    row: usize,
    name: Rect,
    response: &Response,
) -> bool {
    let press: Press = ui.data(|data| data.get_temp(id(side)).unwrap_or_default());
    let is_single = !response.double_clicked() && !response.triple_clicked();
    let is_plain = ui.input(|input| input.modifiers.is_none());
    let is_on_name = |at: Pos2| name.expand(3.0).contains(at);
    press.is_here
        && is_single
        && is_plain
        && response.clicked_by(PointerButton::Primary)
        && response.interact_pointer_pos().is_some_and(is_on_name)
        && tab.is_only_choice(row)
        && tab.can_rename()
}

/// Remembers the click on an item.
pub fn begin(ui: &Ui, tab: &mut Tab, row: usize) {
    if let Some(Row::Entry(item)) = tab.row(row) {
        let key = item.key().into_owned();
        let since = ui.input(|input| input.time);
        tab.again = Some(Again { key, since });
    }
}

/// Opens the field for the new name when it is time, or forgets it if the user wants something
/// else.
pub fn wait(ui: &Ui, tab: &mut Tab, is_ready: bool, acts: &mut Vec<Act>) {
    let Some(again) = &tab.again else { return };
    let is_same = tab.current().is_some_and(|item| item.key() == again.key);
    let is_reachable = ui.memory(|memory| memory.is_above_modal_layer(ui.layer_id()));
    let (now, is_over) = ui.input(|input| {
        let is_other = |event: &Event| {
            matches!(
                event,
                Event::Key { pressed: true, .. }
                    | Event::Text(_)
                    | Event::PointerButton { pressed: true, .. }
                    | Event::MouseWheel { .. }
                    | Event::WindowFocused(_)
            )
        };
        // Those of the click itself are in the same frame.
        let is_later = input.time > again.since;
        let is_over = is_later && input.raw.events.iter().any(is_other);
        (input.time, is_over)
    });
    if !is_ready || !is_same || !is_reachable || is_over {
        tab.again = None;
        return;
    }
    // Until then, another click makes it a double click.
    let wait = ui.options(|options| options.input_options.max_double_click_delay);
    let left = wait - (now - again.since);
    if left > 0.0 {
        ui.request_repaint_after(Duration::from_secs_f64(left));
    } else {
        tab.again = None;
        acts.push(Act::Run(Command::Rename));
    }
}
