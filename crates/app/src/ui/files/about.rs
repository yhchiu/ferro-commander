//! What there is to say about one item, next to its name.
//!
//! All of it comes with the list. Nothing is opened, and no server is asked.

use crate::{
    format,
    i18n::{fill, t},
    remarks::Remarks,
    settings::View,
    source::Item,
    tab::{Row, Tab},
    theme::{self, palette},
    ui::{line, shortened, text_width},
};
use egui::{
    Align, Color32, Event, FontId, Galley, Id, Rect, Response, Sense, Ui, WidgetInfo, WidgetType,
    text::{LayoutJob, TextWrapping},
    vec2,
};
use ferro_core::{attributes, sort::Listed};
use ferro_vfs::Entry;
use std::{borrow::Cow, sync::Arc, time::Duration};

/// The height of the line about the item under the cursor.
pub const LINE: f32 = 22.0;

/// Permissions as Unix writes them, or the letters that Windows has for attributes.
pub fn rights(entry: &Entry) -> Option<String> {
    let letters = || entry.attributes.map(attributes::letters);
    let rights = entry.mode.map(attributes::permissions).or_else(letters);
    rights.filter(|text| !text.is_empty())
}

/// The name of an item. In lists of several folders, its folder belongs to it.
fn whole_name(item: &Item) -> String {
    ferro_vfs::names::display(&item.key()).into_owned()
}

/// Tells about the item under the cursor in one line: the name at the left, all else at the
/// right. A long name is shortened in the middle, so that its end stays.
pub fn cursor_line(ui: &Ui, area: Rect, tab: &Tab) {
    let p = palette(ui);
    let font = FontId::proportional(12.0);
    let (name, facts) = match tab.row(tab.cursor()) {
        None => return,
        Some(Row::Parent) => ("..".to_owned(), Vec::new()),
        Some(Row::Entry(item)) => {
            let size = tab.size_of(item).map(format::size);
            let facts = [size, item.modified.map(format::time), rights(item)];
            (whole_name(item), facts.into_iter().flatten().collect())
        }
    };
    let widths = facts.iter().map(|fact| text_width(ui, fact, font.clone()));
    let (count, room) = fitting(&widths.collect::<Vec<_>>(), area.width());
    let mut right = area.right();
    for fact in facts[..count].iter().rev() {
        let area = area.with_max_x(right);
        right = line(ui, area, fact, font.clone(), p.dim, Align::Max).left() - GAP;
    }
    let name = shortened(ui, &name, font.clone(), room);
    line(ui, area, &name, font, p.text, Align::Min);
}

const GAP: f32 = 14.0;

/// How many of these facts have room next to a name, and how much room it has then. The last
/// ones are left out first, and the first one always stays.
fn fitting(facts: &[f32], width: f32) -> (usize, f32) {
    const NAME: f32 = 80.0;
    let room = |count: usize| width - facts[..count].iter().map(|fact| fact + GAP).sum::<f32>();
    let mut count = facts.len();
    while count > 1 && room(count) < NAME {
        count -= 1;
    }
    (count, room(count).max(0.0))
}

/// What a hint tells about an item.
#[derive(Debug, Default, PartialEq)]
pub struct Hint {
    name: Option<String>,
    /// With their titles. Some have none.
    facts: Vec<(Cow<'static, str>, String)>,
    note: Option<String>,
}

impl Hint {
    /// Everything that the list knows, or without `is_full` only what cannot be seen in it.
    /// `None` means that there is nothing to tell. `is_cut` tells whether its name is cut.
    pub fn new(tab: &Tab, item: &Item, is_cut: bool, is_full: bool) -> Option<Self> {
        // Only one view has room to tell where the items of a mixed list are.
        let is_elsewhere = tab.view() != View::Details && !item.folder().is_empty();
        let hint = Self {
            name: (is_full || is_cut || is_elsewhere).then(|| whole_name(item)),
            facts: match is_full {
                true => {
                    let facts = facts(item, tab.size_of(item)).into_iter();
                    facts.map(|(title, value)| (title.into(), value)).collect()
                }
                false => Vec::new(),
            },
            note: item
                .online_only
                .then(|| fill(t().online_only_hint, &[&format::size(item.size)])),
        };
        (hint != Self::default()).then_some(hint)
    }

    /// Adds what the system says.
    pub fn add(&mut self, remarks: Remarks) {
        let title = t().owner;
        if let Some(owner) = remarks.owner
            && !self.facts.iter().any(|(known, _)| known == title)
        {
            self.facts.push((title.into(), owner));
        }
        for line in remarks.lines.into_iter().take(12) {
            // Other colons can be parts of paths and times.
            let parts = [": ", "："].iter().find_map(|colon| line.split_once(colon));
            self.facts.push(match parts {
                Some((title, value)) => (title.to_owned().into(), value.trim().to_owned()),
                None => ("".into(), line),
            });
        }
    }

    pub fn show(&self, ui: &mut Ui) {
        const WIDEST: f32 = 380.0;
        const WIDEST_TITLE: f32 = 140.0;
        const GAP: f32 = 12.0;
        let p = palette(ui);
        let font = FontId::proportional(12.5);
        let widest = WIDEST.min(ui.ctx().content_rect().width() - 40.0);
        ui.spacing_mut().item_spacing.y = 4.0;
        let paragraph = |ui: &mut Ui, text: &str, font: FontId, color| {
            let text = wrapped(ui, text, font, color, widest, ROWS);
            let (place, response) = ui.allocate_exact_size(text.size(), Sense::hover());
            response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, text.text()));
            ui.painter().galley(place.min, text, color);
        };
        if let Some(name) = &self.name {
            paragraph(ui, name, theme::medium(13.0), p.text);
        }
        let titles = self.facts.iter();
        let titles = titles.map(|(title, _)| text_width(ui, title, font.clone()));
        let titles = titles.fold(0.0, f32::max).min(WIDEST_TITLE) + GAP;
        for (title, value) in &self.facts {
            if title.is_empty() {
                paragraph(ui, value, font.clone(), p.text);
                continue;
            }
            let text = wrapped(ui, value, font.clone(), p.text, widest - titles, ROWS);
            let size = vec2(titles, 0.0) + text.size();
            let (place, response) = ui.allocate_exact_size(size, Sense::hover());
            let name = || format!("{title}: {value}");
            response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, name()));
            let title = wrapped(ui, title, font.clone(), p.dim, titles - GAP, 1);
            ui.painter().galley(place.min, title, p.dim);
            let start = place.min + vec2(titles, 0.0);
            ui.painter().galley(start, text, p.text);
        }
        if let Some(note) = &self.note {
            paragraph(ui, note, font, p.dim);
        }
    }
}

/// The most lines that a text has in hints. Paths can be very long.
const ROWS: usize = 8;

fn wrapped(
    ui: &Ui,
    text: &str,
    font: FontId,
    color: Color32,
    width: f32,
    rows: usize,
) -> Arc<Galley> {
    let mut job = LayoutJob::simple(text.to_owned(), font, color, width);
    job.wrap = TextWrapping {
        max_rows: rows,
        ..job.wrap
    };
    ui.fonts_mut(|fonts| fonts.layout_job(job))
}

/// All that is known about an item besides its name. `size` is missing for folders that
/// nobody has counted.
fn facts(entry: &Entry, size: Option<u64>) -> Vec<(&'static str, String)> {
    let t = t();
    let size = size.map(|size| match size {
        ..1024 => format::size(size),
        _ => fill(t.bytes, &[&format::size(size), &format::exact(size)]),
    });
    let time = |time: Option<i64>| time.map(format::exact_time).filter(|time| !time.is_empty());
    let rights = match entry.mode {
        Some(_) => t.permissions,
        None => t.attributes,
    };
    let display = |target: &String| ferro_vfs::names::display(target).into_owned();
    let facts = [
        (t.link_target, entry.link_target.as_ref().map(display)),
        (t.col_size, size),
        (t.col_modified, time(entry.modified)),
        (t.created, time(entry.created)),
        (t.accessed, time(entry.accessed)),
        (rights, self::rights(entry)),
        (t.owner, entry.owner.as_deref().map(str::to_owned)),
        (t.group, entry.group.as_deref().map(str::to_owned)),
    ];
    let known = facts.into_iter();
    known
        .filter_map(|(label, value)| Some((label, value?)))
        .collect()
}

/// Whether the mouse rests on an item, so that a hint may be next to it. Other hints also
/// appear at once when the mouse comes from an item that has one, but here it moves over many.
pub fn is_resting(ui: &Ui, response: &Response) -> bool {
    if !response.hovered() {
        return false;
    }
    let (now, rest) = ui.input(|input| (input.time, input.pointer.time_since_last_movement()));
    let is_typing = ui.data(|data| data.get_temp::<f64>(typed_id()));
    if is_typing.is_some_and(|typed| now - typed <= f64::from(rest)) {
        // Who uses the keys does not look at the mouse.
        return false;
    }
    let left = ui.style().interaction.tooltip_delay - rest;
    if left <= 0.0 || response.is_tooltip_open() {
        return true;
    }
    ui.ctx()
        .request_repaint_after(Duration::from_secs_f32(left));
    false
}

fn typed_id() -> Id {
    Id::new("last key for hints")
}

/// Remembers when a key was pressed.
pub fn watch_keys(ui: &Ui) {
    let typed = ui.input(|input| {
        let is_key = |event: &Event| matches!(event, Event::Key { pressed: true, .. });
        // The others may already have been used.
        let events = &input.raw.events;
        events.iter().any(is_key).then_some(input.time)
    });
    if let Some(typed) = typed {
        ui.data_mut(|data| data.insert_temp(typed_id(), typed));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferro_vfs::Kind;

    #[test]
    fn only_what_is_known_is_told() {
        let entry = Entry::new("a", Kind::File);
        assert_eq!(facts(&entry, Some(1000)), [("Size", "1000 B".to_owned())]);
        // A folder that nobody has counted, on a server that tells nothing
        assert_eq!(facts(&Entry::new("a", Kind::Dir), None), []);
        let link = Entry {
            link_target: Some("../b".to_owned()),
            mode: Some(0o777),
            owner: Some("me".into()),
            group: Some("1000".into()),
            ..Entry::new("a", Kind::LinkToDir)
        };
        let expected = [
            ("Target", "../b"),
            ("Permissions", "rwxrwxrwx"),
            ("Owner", "me"),
            ("Group", "1000"),
        ];
        assert_eq!(facts(&link, None), expected.map(|(a, b)| (a, b.to_owned())));
        let file = Entry {
            modified: Some(0),
            created: Some(1),
            accessed: Some(i64::MAX),
            attributes: Some(0x20),
            ..entry
        };
        let labels = facts(&file, Some(1_234_567)).into_iter();
        let labels: Vec<_> = labels
            .map(|(label, value)| match label {
                "Size" | "Attributes" => value,
                // Depends on where the computer is.
                _ => label.to_owned(),
            })
            .collect();
        let size = "1.18 MB (1,234,567 bytes)";
        assert_eq!(labels, [size, "Modified", "Created", "A"]);
    }

    #[test]
    fn a_name_keeps_some_room() {
        let facts = [40.0, 100.0, 60.0];
        assert_eq!(fitting(&facts, 400.0), (3, 158.0));
        assert_eq!(fitting(&facts, 322.0), (3, 80.0));
        assert_eq!(fitting(&facts, 321.0), (2, 153.0));
        assert_eq!(fitting(&facts, 247.0), (1, 193.0));
        // The first one stays, however narrow it is.
        assert_eq!(fitting(&facts, 100.0), (1, 46.0));
        assert_eq!(fitting(&facts, 30.0), (1, 0.0));
        assert_eq!(fitting(&[], 50.0), (0, 50.0));
    }

    #[test]
    fn rights_are_written_like_the_system_does() {
        let entry = |mode, attributes| Entry {
            mode,
            attributes,
            ..Entry::new("a", Kind::File)
        };
        assert_eq!(rights(&entry(None, None)), None);
        assert_eq!(rights(&entry(Some(0o644), None)).unwrap(), "rw-r--r--");
        assert_eq!(rights(&entry(None, Some(0x23))).unwrap(), "RHA");
        assert_eq!(rights(&entry(Some(0o755), Some(1))).unwrap(), "rwxr-xr-x");
        // An ordinary file without any
        assert_eq!(rights(&entry(None, Some(0x80))), None);
    }
}
