//! Order of the items in a listing.

use ferro_vfs::Entry;
use std::{cmp::Ordering, iter::Peekable, str::Chars};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Column {
    #[default]
    Name,
    Extension,
    Size,
    Modified,
    /// Where the item is, see [`Listed::folder`].
    Folder,
}

/// An item of a list.
pub trait Listed {
    fn entry(&self) -> &Entry;

    /// Where the item is, in lists of items from many folders.
    fn folder(&self) -> &str {
        ""
    }
}

impl Listed for Entry {
    fn entry(&self) -> &Entry {
        self
    }
}

/// Sorts a listing. Folders always come first.
pub fn sort<T: Listed>(items: &mut [T], column: Column, descending: bool) {
    items.sort_by(|x, y| {
        let (a, b) = (x.entry(), y.entry());
        let folders_first = b.kind.is_dir_like().cmp(&a.kind.is_dir_like());
        let order = match column {
            Column::Name => Ordering::Equal,
            Column::Extension => natural(a.split_name().1, b.split_name().1),
            Column::Size => a.size.cmp(&b.size),
            Column::Modified => a.modified.cmp(&b.modified),
            Column::Folder => natural(x.folder(), y.folder()),
        };
        let order = order
            .then_with(|| natural(&a.name, &b.name))
            .then_with(|| natural(x.folder(), y.folder()));
        folders_first.then(if descending { order.reverse() } else { order })
    });
}

/// Compares names like people do: ignoring case, and numbers by value, so that
/// `page 9` comes before `page 10`.
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut left, mut right) = (a.chars().peekable(), b.chars().peekable());
    loop {
        let order = match (left.peek(), right.peek()) {
            // Names that differ only in case or leading zeros need an order too.
            (None, None) => return a.cmp(b),
            (None, _) => Ordering::Less,
            (_, None) => Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let (x, y) = (number(&mut left), number(&mut right));
                x.len().cmp(&y.len()).then_with(|| x.cmp(&y))
            }
            (Some(&x), Some(&y)) => {
                left.next();
                right.next();
                if x == y {
                    Ordering::Equal
                } else {
                    x.to_lowercase().cmp(y.to_lowercase())
                }
            }
        };
        if order.is_ne() {
            return order;
        }
    }
}

/// Takes the digits at the front, without leading zeros.
fn number(chars: &mut Peekable<Chars>) -> String {
    let mut digits = String::new();
    while let Some(digit) = chars.next_if(char::is_ascii_digit) {
        if digit != '0' || !digits.is_empty() {
            digits.push(digit);
        }
    }
    digits
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferro_vfs::Kind;

    #[test]
    fn numbers_count_by_value() {
        let mut names = [
            "Img12.png",
            "img10.png",
            "IMG9.png",
            "img009.png",
            "img.png",
            "a",
            "img2b",
            "img2a",
        ];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(
            names,
            [
                "a",
                "img.png",
                "img2a",
                "img2b",
                "IMG9.png",
                "img009.png",
                "img10.png",
                "Img12.png"
            ]
        );
        let long = "9".repeat(50);
        assert_eq!(natural(&long, &format!("1{long}")), Ordering::Less);
    }

    #[test]
    fn folders_stay_on_top() {
        let entry = |name: &str, kind, size| Entry {
            size,
            ..Entry::new(name, kind)
        };
        let mut entries = vec![
            entry("b.txt", Kind::File, 1),
            entry("a.zip", Kind::File, 2),
            entry("folder", Kind::Dir, 0),
            entry("link", Kind::LinkToDir, 0),
        ];
        let names = |entries: &[Entry]| {
            let names: Vec<_> = entries.iter().map(|e| e.name.clone()).collect();
            names.join(" ")
        };
        sort(&mut entries, Column::Name, true);
        assert_eq!(names(&entries), "link folder b.txt a.zip");
        sort(&mut entries, Column::Size, false);
        assert_eq!(names(&entries), "folder link b.txt a.zip");
        sort(&mut entries, Column::Extension, false);
        assert_eq!(names(&entries), "folder link b.txt a.zip");
    }
}
