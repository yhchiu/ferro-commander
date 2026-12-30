//! What there is to say about one item, next to its name.
//!
//! All of it comes with the list. Nothing is opened, and no server is asked.

use crate::{
    format,
    source::Item,
    tab::{Row, Tab},
    theme::palette,
    ui::{line, shortened, text_width},
};
use egui::{Align, FontId, Rect, Ui};
use ferro_vfs::Entry;

/// The height of the line about the item under the cursor.
pub const LINE: f32 = 22.0;

/// Permissions as Unix writes them, or the letters that Windows has for attributes.
pub fn rights(entry: &Entry) -> Option<String> {
    let letters = || entry.attributes.map(format::attributes);
    let rights = entry.mode.map(format::mode).or_else(letters);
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

#[cfg(test)]
mod tests {
    use super::*;
    use ferro_vfs::Kind;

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
