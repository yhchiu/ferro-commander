//! Changing names right in the list.

use crate::{
    app::Act,
    archives,
    background::Task,
    format,
    i18n::t,
    tab::{Row, Tab},
    theme::palette,
    ui::{complaint, fields, pane::select},
};
use egui::{Area, Context, Frame, Id, Key, Margin, Modifiers, Order, Rect, TextEdit, Ui};
use egui::{WidgetInfo, WidgetType};
use ferro_core::{Location, rename};
use ferro_vfs::{ErrorKind, VfsError};

/// A name that is being changed.
pub struct Naming {
    /// The item, see [`crate::source::Item::key`].
    key: String,
    folder: Location,
    old: String,
    text: String,
    /// Characters in front of the extension, which usually stays.
    stem: usize,
    /// The field has not got the keyboard so far.
    is_new: bool,
    work: Option<Task<()>>,
    error: Option<VfsError>,
    /// The item to go on with.
    next: Option<String>,
}

/// What the user wants to do with the name.
enum Wish {
    Apply {
        /// Go on with the row this far away.
        step: isize,
    },
    /// Something else was clicked.
    Leave,
    Cancel,
}

fn field_id(side: usize) -> Id {
    Id::new(("naming", side))
}

/// Begins with the item under the cursor.
pub fn start(tab: &mut Tab) {
    tab.naming = tab.current().map(|item| Naming {
        key: item.key().into_owned(),
        folder: tab.holder(item),
        old: item.name.clone(),
        text: item.name.clone(),
        stem: item.split_name().0.chars().count(),
        is_new: true,
        work: None,
        error: None,
        next: None,
    });
    tab.reveal |= tab.naming.is_some();
}

impl Naming {
    pub fn is_busy(&self) -> bool {
        self.work.is_some()
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    /// Whether there is something to do.
    fn is_changed(&self) -> bool {
        self.text != self.old
    }

    fn rename(&mut self, context: &Context) {
        let (folder, old, new) = (self.folder.clone(), self.old.clone(), self.text.clone());
        self.error = None;
        self.work = Some(Task::start(context, move || {
            let place = folder.child(&old);
            archives::let_go(|file| file.is_in(&place));
            rename::rename(&*folder.fs, &folder.path, &old, &new)
        }));
    }

    /// The change, once it is done.
    fn result(&mut self) -> Option<Act> {
        let result = self.work.as_ref()?.poll()?;
        self.work = None;
        match result {
            Ok(()) => {
                let path = &self.folder.path;
                let moves = vec![(path.child(&self.old), path.child(&self.text))];
                Some(Act::Renamed(self.folder.clone(), moves))
            }
            Err(error) => {
                // The user does not want to change the archive that it is in.
                let is_refused = error.kind == ErrorKind::Cancelled;
                self.error = (!is_refused).then_some(error);
                self.is_new = true;
                None
            }
        }
    }
}

/// The item `step` rows away from the one at `row`.
fn neighbour(tab: &Tab, row: usize, step: isize) -> Option<String> {
    match tab.row(row.checked_add_signed(step)?)? {
        Row::Parent => None,
        Row::Entry(item) => Some(item.key().into_owned()),
    }
}

/// Puts the field over the name of the item, which is in `area` and in the row
/// `row`. Takes care of everything until the name is changed or not wanted.
pub fn show(
    ui: &mut Ui,
    area: Rect,
    side: usize,
    is_active: bool,
    row: usize,
    tab: &mut Tab,
    acts: &mut Vec<Act>,
) {
    let Some(mut naming) = tab.naming.take() else {
        return;
    };
    if let Some(renamed) = naming.result() {
        acts.push(renamed);
        go_on(tab, naming.next);
        return;
    }
    let wish = field(ui, area, side, is_active, &mut naming);
    let is_valid = rename::is_valid(&naming.text);
    match wish {
        _ if naming.is_busy() => {}
        Some(Wish::Cancel) => return,
        Some(Wish::Leave) if !is_valid || !naming.is_changed() => return,
        Some(Wish::Leave) => naming.rename(ui.ctx()),
        Some(Wish::Apply { step }) if is_valid => {
            naming.next = (step != 0).then(|| neighbour(tab, row, step)).flatten();
            if !naming.is_changed() {
                go_on(tab, naming.next);
                return;
            }
            naming.rename(ui.ctx());
        }
        Some(Wish::Apply { .. }) | None => {}
    }
    tab.naming = Some(naming);
}

fn go_on(tab: &mut Tab, next: Option<String>) {
    if let Some(key) = next {
        tab.select(&key);
        start(tab);
    }
}

fn field(
    ui: &mut Ui,
    area: Rect,
    side: usize,
    is_active: bool,
    naming: &mut Naming,
) -> Option<Wish> {
    let id = field_id(side);
    let p = palette(ui);
    if naming.is_new && !naming.is_busy() {
        naming.is_new = false;
        ui.memory_mut(|memory| memory.request_focus(id));
        // After an error, the text is as the user wrote it.
        if naming.error.is_none() {
            select(ui, id, 0, naming.stem);
        }
    }
    let mut wish = None;
    let is_reachable = ui.memory(|memory| memory.is_above_modal_layer(ui.layer_id()));
    if is_reachable && ui.memory(|memory| memory.has_focus(id)) {
        let keys = [
            (Modifiers::NONE, Key::Enter, 0),
            (Modifiers::NONE, Key::ArrowUp, -1),
            (Modifiers::NONE, Key::ArrowDown, 1),
            (Modifiers::SHIFT, Key::Tab, -1),
            (Modifiers::NONE, Key::Tab, 1),
        ];
        for (modifiers, key, step) in keys {
            if ui.input_mut(|input| input.consume_key(modifiers, key)) {
                wish = Some(Wish::Apply { step });
            }
        }
    }
    if is_reachable && ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape)) {
        wish = Some(Wish::Cancel);
    }

    // Hides the old name.
    ui.painter().rect_filled(area, 0.0, p.surface);
    ui.painter().rect_filled(area, 0.0, p.hover);
    let before = naming.text.clone();
    let edit = TextEdit::singleline(&mut naming.text)
        .margin(Margin::symmetric(5, 3))
        .vertical_align(egui::Align::Center)
        .return_key(None)
        // Tab goes on with the next name.
        .lock_focus(true)
        .desired_width(area.width());
    let is_busy = naming.work.is_some();
    let place = area.with_max_y(area.bottom().min(area.top() + 26.0));
    let field = |ui: &mut Ui| fields::text(ui, id, edit).response.response;
    let response = ui.add_enabled_ui(!is_busy, |ui| ui.put(place, field)).inner;
    response.widget_info(|| WidgetInfo::labeled(WidgetType::TextEdit, !is_busy, t().new_name));
    if naming.text != before {
        naming.error = None;
    }

    let problem = match &naming.error {
        Some(error) => Some(format::error(error)),
        None if naming.text.is_empty() || rename::is_valid(&naming.text) => None,
        None => Some(t().invalid_name.to_owned()),
    };
    if let Some(problem) = problem {
        Area::new(id.with("problem"))
            .order(Order::Foreground)
            .fixed_pos(response.rect.left_bottom() + egui::vec2(0.0, 4.0))
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_max_width(360.0);
                    complaint(ui, &problem);
                });
            });
    }

    // The keyboard comes back from dialogs, but not after a click.
    let is_left = !ui.memory(|memory| memory.has_focus(id)) && !is_busy && is_reachable;
    if wish.is_none() && is_left {
        if !is_active || ui.input(|input| input.pointer.any_click()) {
            wish = Some(Wish::Leave);
        } else {
            ui.memory_mut(|memory| memory.request_focus(id));
        }
    }
    wish
}
