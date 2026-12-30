//! Shows what is known about files and folders, and changes their attributes.

use super::{
    complaint,
    dialogs::{Choice, close_footer, footer, window},
    dropdown, fields, note,
};
use crate::{
    app::Act,
    format,
    i18n::{fill, t},
    theme::{self, palette},
};
use egui::{
    Align, Checkbox, Context, Frame, Grid, Id, Key, Layout, Margin, Response, RichText, Stroke,
    TextEdit, Ui, WidgetInfo, WidgetType, vec2,
};
use ferro_core::{
    Location,
    attributes::{self, ALL_BITS, Attributes, Which},
    jobs::Action,
    search::Measure,
};
use ferro_vfs::{Caps, Entry, Kind};

/// Marks of Windows, as bits of [`Boxes`].
const READONLY: u32 = 1;
const HIDDEN: u32 = 2;

/// Boxes for several items. One that is different for them stays undecided, until the user
/// decides it for all.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Boxes {
    /// Bits that are the same for all items, and what they are.
    same: u32,
    common: u32,
    /// Bits that the user has chosen, and what they become.
    mask: u32,
    bits: u32,
}

impl Boxes {
    fn new(items: impl Iterator<Item = u32>) -> Self {
        let mut boxes = Self::default();
        for (index, bits) in items.enumerate() {
            match index {
                0 => (boxes.same, boxes.common) = (u32::MAX, bits),
                _ => boxes.same &= !(boxes.common ^ bits),
            }
        }
        boxes.common &= boxes.same;
        boxes
    }

    /// What a box shows if the user leaves it alone. There is no telling what is inside of
    /// folders.
    fn before(&self, bit: u32, inside: bool) -> Option<bool> {
        (!inside && self.same & bit != 0).then_some(self.common & bit != 0)
    }

    fn state(&self, bit: u32, inside: bool) -> Option<bool> {
        match self.mask & bit != 0 {
            true => Some(self.bits & bit != 0),
            false => self.before(bit, inside),
        }
    }

    fn set(&mut self, bit: u32, state: Option<bool>) {
        self.mask &= !bit;
        self.bits &= !bit;
        if let Some(is_on) = state {
            self.mask |= bit;
            self.bits |= if is_on { bit } else { 0 };
        }
    }

    /// Goes on to the next state. What was undecided can become that again.
    fn click(&mut self, bit: u32, inside: bool) {
        let before = self.before(bit, inside);
        let next = match self.state(bit, inside) {
            None => Some(true),
            Some(true) => Some(false),
            Some(false) => before.is_some().then_some(true),
        };
        self.set(bit, next.filter(|_| next != before));
    }

    /// The bits that really change, and what they become.
    fn changes(&self, inside: bool) -> (u32, u32) {
        let mask = match inside {
            true => self.mask,
            false => self.mask & !(self.same & !(self.common ^ self.bits)),
        };
        (mask, self.bits & mask)
    }

    /// The value of all `bits`, if they are decided.
    fn value(&self, bits: u32, inside: bool) -> Option<u32> {
        let known = if inside { 0 } else { self.same & !self.mask };
        let value = self.common & known | self.bits;
        ((known | self.mask) & bits == bits).then_some(value & bits)
    }
}

pub struct Properties {
    dir: Location,
    /// The items and the folders they are in.
    items: Vec<(Location, Entry)>,
    folders: Vec<Measure>,
    /// What can be changed. Links are left out.
    caps: Caps,
    has_links: bool,
    has_files: bool,
    has_folders: bool,
    permissions: Boxes,
    /// The permissions as a number, which the user can type too.
    number: String,
    marks: Boxes,
    /// The time of all items, or empty if they have different ones.
    time_before: String,
    time: String,
    /// Whether to change what is in the folders too, and which of that.
    inside: bool,
    which: Which,
}

impl Properties {
    /// `dir` is the folder that has all of the items in it or below it.
    pub fn new(mut dir: Location, items: Vec<(Location, Entry)>, context: &Context) -> Self {
        let folders = items
            .iter()
            .filter(|(_, entry)| entry.kind == Kind::Dir)
            .map(|(folder, entry)| {
                let context = context.clone();
                Measure::start(folder.child(&entry.name), move || context.request_repaint())
            })
            .collect();
        if let [(folder, _)] = &items[..] {
            dir = folder.clone();
        }
        let changeable = items.iter().map(|(_, entry)| entry);
        let changeable: Vec<_> = changeable.filter(|entry| !entry.kind.is_link()).collect();
        let is_folder = |entry: &&&Entry| entry.kind == Kind::Dir;
        let permissions = match changeable.iter().all(|entry| entry.mode.is_some()) {
            true => Boxes::new(changeable.iter().filter_map(|entry| entry.mode)),
            false => Boxes::default(),
        };
        let mark = |bit, is_set| if is_set { bit } else { 0 };
        let mut marks = Boxes::new(
            changeable
                .iter()
                .map(|entry| mark(HIDDEN, entry.hidden) | mark(READONLY, entry.readonly)),
        );
        // Folders only look as if they could have this mark.
        let files = changeable.iter().filter(|entry| entry.kind != Kind::Dir);
        let of_files = Boxes::new(files.map(|entry| mark(READONLY, entry.readonly)));
        marks.same = marks.same & !READONLY | of_files.same & READONLY;
        marks.common = marks.common & !READONLY | of_files.common & READONLY;
        let mut times = changeable.iter().map(|entry| entry.modified);
        let first = times.next().flatten();
        let time = first.filter(|_| times.all(|time| time == first));
        let time = time.map(format::exact_time).unwrap_or_default();
        let mut form = Self {
            has_links: changeable.len() < items.len(),
            has_files: changeable.iter().any(|entry| entry.kind != Kind::Dir),
            has_folders: changeable.iter().filter(is_folder).count() > 0,
            caps: match changeable.is_empty() {
                true => Caps::default(),
                false => dir.fs.caps(),
            },
            dir,
            folders,
            permissions,
            number: String::new(),
            marks,
            time: time.clone(),
            time_before: time,
            inside: false,
            which: Which::All,
            items,
        };
        form.write_number();
        form
    }

    /// Writes the permissions of the boxes as a number.
    fn write_number(&mut self) {
        let number = self.permissions.value(ALL_BITS, self.inside);
        self.number = number.map(octal).unwrap_or_default();
    }

    /// Decides the boxes for the number that the user typed.
    fn read_number(&mut self) {
        let Some(number) = parse_octal(&self.number) else {
            return;
        };
        for bit in (0..12).map(|bit| 1 << bit) {
            let is_on = Some(number & bit != 0);
            let before = self.permissions.before(bit, self.inside);
            self.permissions.set(bit, is_on.filter(|_| is_on != before));
        }
    }

    /// The time that everything had before, as far as that is known.
    fn time_before(&self) -> &str {
        if self.inside { "" } else { &self.time_before }
    }

    fn set_inside(&mut self, inside: bool) {
        let is_same_time = self.time == self.time_before();
        self.inside = inside;
        if is_same_time {
            self.time = self.time_before().to_owned();
        }
        self.write_number();
    }

    /// What the user wants to change, or what is wrong with it.
    fn changes(&self) -> Result<Attributes, &'static str> {
        let is_number = self.number.is_empty() || parse_octal(&self.number).is_some();
        if self.caps.has(Caps::SET_MODE) && !is_number {
            return Err(t().not_octal);
        }
        let (mask, bits) = self.permissions.changes(self.inside);
        let (marks, set) = self.marks.changes(self.inside);
        let mark = |bit| (marks & bit != 0).then_some(set & bit != 0);
        let time = self.time.trim();
        let modified = match time.is_empty() || time == self.time_before() {
            true => None,
            false => Some(format::parse_time(time).ok_or(t().no_time)?),
        };
        Ok(Attributes {
            mask: mask & ALL_BITS,
            bits: bits & ALL_BITS,
            modified,
            readonly: mark(READONLY),
            hidden: mark(HIDDEN),
            inside: self.inside.then_some(self.which),
        })
    }

    /// Draws the dialog. Returns whether it stays.
    pub fn show(&mut self, context: &Context, id: Id, is_new: bool, acts: &mut Vec<Act>) -> bool {
        let names = self.items.iter().map(|(_, entry)| format::name(entry));
        let names: Vec<_> = names.collect();
        let title = match &names[..] {
            [name] => name.clone(),
            _ => fill(t().items, &[&names.len()]),
        };
        let choice = window(context, id, 460.0, &title, |ui| {
            let grid = Grid::new(id.with("facts")).num_columns(2);
            grid.spacing([24.0, 8.0]).show(ui, |ui| self.facts(ui, id));
            let submitted = self.form(ui, id);
            let changes = self.changes();
            if let Err(error) = &changes {
                complaint(ui, error);
            }
            let nothing = Attributes {
                inside: self.inside.then_some(self.which),
                ..Attributes::default()
            };
            if changes == Ok(nothing) && !self.inside {
                close_footer(ui, is_new)
            } else {
                let is_ready = changes.is_ok_and(|changes| changes != nothing);
                footer(ui, t().apply, false, is_ready, false, submitted)
            }
        });
        if choice == Some(Choice::Go)
            && let Ok(attributes) = self.changes()
        {
            let items = self.items.iter();
            let items = items.filter(|(_, entry)| !entry.kind.is_link());
            let items = items.map(|(folder, entry)| folder.path.child(&entry.name));
            acts.push(Act::Start(Action::Change {
                fs: self.dir.fs.clone(),
                items: items.collect(),
                attributes,
            }));
        }
        choice.is_none()
    }

    /// Draws what can be changed. Returns whether Enter was pressed in a field.
    fn form(&mut self, ui: &mut Ui, id: Id) -> bool {
        let mut submitted = false;
        if self.caps.has(Caps::SET_MODE) {
            submitted |= self.permissions(ui, id);
        }
        if self.caps.has(Caps::SET_MARKS) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 20.0;
                let has_files = self.has_files || self.inside;
                for (bit, label, is_possible) in [
                    (READONLY, t().readonly, has_files),
                    (HIDDEN, t().hidden, true),
                ] {
                    let state = self.marks.state(bit, self.inside);
                    let shown = ui.add_enabled_ui(is_possible, |ui| tristate(ui, state, label, ""));
                    if shown.inner.clicked() {
                        self.marks.click(bit, self.inside);
                    }
                }
            });
        }
        if self.caps.has(Caps::SET_MODIFIED) {
            submitted |= self.time_field(ui, id);
        }
        let can_change = [Caps::SET_MODE, Caps::SET_MARKS, Caps::SET_MODIFIED];
        if can_change.iter().any(|cap| self.caps.has(*cap)) {
            if self.has_folders {
                let mut inside = self.inside;
                if ui.checkbox(&mut inside, t().change_inside).changed() {
                    self.set_inside(inside);
                }
                if self.inside {
                    let choices = [
                        (Which::All, t().files_and_folders_too),
                        (Which::Files, t().only_files),
                        (Which::Folders, t().only_folders),
                    ];
                    dropdown(
                        ui,
                        id.with("which"),
                        t().what_changes,
                        &mut self.which,
                        choices,
                    );
                }
            }
            if self.has_links {
                note(ui, t().links_stay);
            }
        }
        submitted
    }

    fn time_field(&mut self, ui: &mut Ui, id: Id) -> bool {
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            note(ui, t().col_modified);
            let size = vec2(ui.available_width(), 31.0);
            let layout = Layout::right_to_left(Align::Center);
            let shown = ui.allocate_ui_with_layout(size, layout, |ui| {
                if ui.button(t().set_to_now).clicked() {
                    self.time = format::now();
                }
                let edit = TextEdit::singleline(&mut self.time)
                    .margin(Margin::symmetric(10, 7))
                    .return_key(None)
                    .hint_text(t().unchanged)
                    .desired_width(f32::INFINITY);
                let response = fields::text(ui, id.with("time"), edit).response.response;
                response.widget_info(|| {
                    WidgetInfo::labeled(WidgetType::TextEdit, true, t().col_modified)
                });
                response.has_focus() && ui.input(|input| input.key_pressed(Key::Enter))
            });
            shown.inner
        })
        .inner
    }

    fn permissions(&mut self, ui: &mut Ui, id: Id) -> bool {
        let p = palette(ui);
        let frame = Frame::new()
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(theme::RADIUS)
            .inner_margin(12);
        let (inside, mut clicked, mut submitted) = (self.inside, 0, false);
        let boxes = self.permissions;
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            let grid = Grid::new(id.with("mode")).num_columns(4);
            grid.spacing([20.0, 6.0]).show(ui, |ui| {
                let shown = boxes.value(0o777, inside).map(attributes::permissions);
                let shown = shown.unwrap_or_default();
                ui.label(RichText::new(shown).monospace().color(p.dim));
                for title in [t().read, t().write, t().execute] {
                    note(ui, title);
                }
                ui.end_row();
                for (row, who) in [t().owner, t().group, t().others].into_iter().enumerate() {
                    ui.label(who);
                    for (column, what) in [t().read, t().write, t().execute].into_iter().enumerate()
                    {
                        let bit = 1 << (8 - (row * 3 + column));
                        let label = format!("{who}: {what}");
                        if tristate(ui, boxes.state(bit, inside), "", &label).clicked() {
                            clicked = bit;
                        }
                    }
                    ui.end_row();
                }
            });
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                for (bit, label) in [
                    (0o4000, t().set_user_id),
                    (0o2000, t().set_group_id),
                    (0o1000, t().sticky),
                ] {
                    if tristate(ui, boxes.state(bit, inside), label, "").clicked() {
                        clicked = bit;
                    }
                }
            });
            ui.horizontal(|ui| {
                let label = note(ui, t().as_a_number);
                let edit = TextEdit::singleline(&mut self.number)
                    .font(egui::TextStyle::Monospace)
                    .return_key(None)
                    .desired_width(60.0);
                let response = fields::text(ui, id.with("number"), edit).response.response;
                let response = response.labelled_by(label.id);
                response.widget_info(|| {
                    WidgetInfo::labeled(WidgetType::TextEdit, true, t().as_a_number)
                });
                submitted = response.has_focus() && ui.input(|input| input.key_pressed(Key::Enter));
                if response.changed() {
                    self.read_number();
                }
            });
        });
        if clicked != 0 {
            self.permissions.click(clicked, inside);
            self.write_number();
        }
        submitted
    }

    fn facts(&self, ui: &mut Ui, id: Id) {
        let mut fact = |label: &str, value: String| {
            note(ui, label);
            fields::read_only(ui, id.with(label), &value);
            ui.end_row();
        };
        fact(t().location, format::location(&self.dir));
        if let [(_, entry)] = &self.items[..] {
            let target = entry.link_target.clone().unwrap_or_default();
            fact(
                t().kind,
                match entry.kind {
                    Kind::Dir => t().folder.to_owned(),
                    Kind::File => t().kind_file.to_owned(),
                    Kind::LinkToFile | Kind::LinkToDir => fill(t().kind_link, &[&target]),
                    Kind::Other => t().kind_special.to_owned(),
                },
            );
            if entry.online_only {
                fact(t().contents, t().online_only.to_owned());
            }
            if let Some(time) = entry.modified
                && !self.caps.has(Caps::SET_MODIFIED)
            {
                fact(t().col_modified, format::time(time));
            }
        }
        let mut bytes: u64 = self.items.iter().map(|(_, entry)| entry.size).sum();
        let (mut files, mut folders, mut complete) = (0, 0, true);
        for measure in &self.folders {
            let size = measure.size();
            bytes += size.bytes;
            files += size.files;
            folders += size.folders;
            complete &= size.complete;
        }
        let text = fill(t().bytes, &[&format::size(bytes), &format::exact(bytes)]);
        fact(
            t().col_size,
            if complete {
                text
            } else {
                fill(t().at_least, &[&text])
            },
        );
        if !self.folders.is_empty() {
            let numbers = [&format::exact(files), &format::exact(folders)];
            fact(
                t().contains,
                fill(t().files_and_folders, &[numbers[0], numbers[1]]),
            );
        }
    }
}

/// A box that can also be undecided. `label` is for those who cannot see where it is, if
/// there is no `text`.
fn tristate(ui: &mut Ui, state: Option<bool>, text: &str, label: &str) -> Response {
    let mut is_on = state == Some(true);
    let response = ui.add(Checkbox::new(&mut is_on, text).indeterminate(state.is_none()));
    let label = if text.is_empty() { label } else { text };
    let is_enabled = ui.is_enabled();
    response.widget_info(|| {
        let mut info = WidgetInfo::selected(WidgetType::Checkbox, is_enabled, false, label);
        info.selected = state;
        info
    });
    response
}

fn octal(mode: u32) -> String {
    format!("{mode:03o}")
}

fn parse_octal(text: &str) -> Option<u32> {
    let text = text.trim();
    let is_number =
        (3..=4).contains(&text.len()) && text.bytes().all(|digit| digit.is_ascii_digit());
    u32::from_str_radix(text, 8).ok().filter(|_| is_number)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn different_items_leave_boxes_undecided() {
        let mut boxes = Boxes::new([0o644, 0o600].into_iter());
        let state = |boxes: &Boxes| {
            let states = [0o400, 0o040, 0o001].map(|bit| boxes.state(bit, false));
            states.map(|state| state.map_or('?', |is_on| if is_on { '+' } else { '-' }))
        };
        assert_eq!(state(&boxes), ['+', '?', '-']);
        assert_eq!(boxes.value(ALL_BITS, false), None);
        assert_eq!(boxes.changes(false), (0, 0));

        // An undecided one has three states, all others have two.
        for expected in ['+', '-', '?'] {
            boxes.click(0o040, false);
            assert_eq!(state(&boxes), ['+', expected, '-']);
        }
        assert_eq!(boxes.changes(false), (0, 0));
        boxes.click(0o040, false);
        boxes.click(0o400, false);
        assert_eq!(state(&boxes), ['-', '+', '-']);
        assert_eq!(boxes.changes(false), (0o440, 0o040));
        boxes.click(0o400, false);
        assert_eq!(boxes.changes(false), (0o040, 0o040));
        assert_eq!(boxes.value(0o700, false), Some(0o600));
    }

    #[test]
    fn contents_of_folders_are_unknown() {
        let mut boxes = Boxes::new([0o755].into_iter());
        assert_eq!(boxes.value(ALL_BITS, false), Some(0o755));
        assert_eq!(boxes.state(0o400, true), None);
        // The folder has it already, but maybe not everything in it.
        boxes.click(0o400, true);
        assert_eq!(boxes.changes(true), (0o400, 0o400));
        assert_eq!(boxes.changes(false), (0, 0));
    }

    #[test]
    fn permissions_can_be_typed() {
        for (text, number) in [
            ("644", Some(0o644)),
            (" 1777 ", Some(0o1777)),
            ("0755", Some(0o755)),
            ("7", None),
            ("888", None),
            ("+64", None),
            ("", None),
            ("17777", None),
        ] {
            assert_eq!(parse_octal(text), number, "{text}");
        }
    }
}
