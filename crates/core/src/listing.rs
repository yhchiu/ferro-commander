//! Lists of files as texts, with a line for each of them.

use crate::attributes;
use ferro_vfs::{Entry, names::display};
use jiff::{Timestamp, tz::TimeZone};
use std::fmt::Write;

/// What a list tells about a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The path from the listed folder, with slashes.
    path: String,
    is_folder: bool,
    modified: Option<i64>,
    /// Nothing for folders.
    size: Option<u64>,
    /// Permissions, or the attributes of Windows.
    rights: String,
}

impl Row {
    pub fn new(path: &str, entry: &Entry) -> Self {
        let is_folder = entry.kind.is_dir_like();
        let letters = || entry.attributes.map(attributes::letters);
        let rights = entry.mode.map(attributes::permissions).or_else(letters);
        Self {
            path: display(path).into_owned(),
            is_folder,
            modified: entry.modified,
            size: (!is_folder).then_some(entry.size),
            rights: rights.unwrap_or_default(),
        }
    }
}

/// How a list is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Style {
    /// Whether there is more than the names.
    pub is_detailed: bool,
    /// What is between folders.
    pub separator: char,
    /// Whether the text has the mark at its beginning and the ends of lines that the editor of
    /// Windows 7 needs.
    pub is_for_windows: bool,
}

pub fn write(rows: &[Row], style: Style) -> Vec<u8> {
    write_in(rows, style, &TimeZone::system())
}

fn write_in(rows: &[Row], style: Style, zone: &TimeZone) -> Vec<u8> {
    let end = if style.is_for_windows { "\r\n" } else { "\n" };
    let mut text = String::new();
    if style.is_for_windows {
        text.push('\u{FEFF}');
    }
    let details = |row: &Row| {
        let time = row.modified.map(|time| write_time(time, zone));
        let size = row.size.map(|size| size.to_string());
        [time.unwrap_or_default(), size.unwrap_or_default()]
    };
    // All of a column is as wide as its longest text, so that it is straight. The names are
    // last, because some of them are very long.
    let mut widths = [0; 3];
    if style.is_detailed {
        for row in rows {
            let [time, size] = details(row);
            let lengths = [time.len(), size.len(), row.rights.len()];
            widths = std::array::from_fn(|index| widths[index].max(lengths[index]));
        }
    }
    for row in rows {
        if style.is_detailed {
            let [time, size] = details(row);
            let ([first, second, third], rights) = (widths, &row.rights);
            let _ = write!(text, "{time:first$}\t{size:>second$}\t{rights:third$}\t");
        }
        for letter in row.path.chars() {
            match letter {
                // Nothing in a name begins another line or column.
                '\n' => text.push_str("\\n"),
                '\r' => text.push_str("\\r"),
                '\t' => text.push_str("\\t"),
                '/' => text.push(style.separator),
                other => text.push(other),
            }
        }
        if row.is_folder {
            text.push(style.separator);
        }
        text.push_str(end);
    }
    text.into_bytes()
}

fn write_time(milliseconds: i64, zone: &TimeZone) -> String {
    let time = Timestamp::from_millisecond(milliseconds);
    let time = time.map(|time| time.to_zoned(zone.clone()));
    let time = time.map(|time| time.strftime("%Y-%m-%d %H:%M:%S").to_string());
    time.unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferro_vfs::Kind;

    const LINUX: Style = Style {
        is_detailed: true,
        separator: '/',
        is_for_windows: false,
    };

    fn rows() -> Vec<Row> {
        let folder = Entry {
            modified: Some(1_700_000_000_000),
            mode: Some(0o755),
            ..Entry::new("docs", Kind::Dir)
        };
        let large = Entry {
            size: u64::MAX,
            modified: Some(1_700_000_000_999),
            mode: Some(0o640),
            ..Entry::new("large.bin", Kind::File)
        };
        let unknown = Entry {
            size: 7,
            ..Entry::new("報告\n二\t三\r.txt", Kind::LinkToFile)
        };
        vec![
            Row::new("docs", &folder),
            Row::new("docs/large.bin", &large),
            Row::new("報告\n二\t三\r.txt", &unknown),
            Row::new("way", &Entry::new("way", Kind::LinkToDir)),
        ]
    }

    fn text(rows: &[Row], style: Style) -> String {
        let zone = TimeZone::fixed(jiff::tz::offset(8));
        String::from_utf8(write_in(rows, style, &zone)).unwrap()
    }

    #[test]
    fn each_file_has_a_line() {
        let brief = Style {
            is_detailed: false,
            ..LINUX
        };
        let expected = "docs/\ndocs/large.bin\n報告\\n二\\t三\\r.txt\nway/\n";
        assert_eq!(text(&rows(), brief), expected);
        assert_eq!(text(&[], brief), "");
    }

    #[test]
    fn columns_are_straight() {
        let expected = [
            "2023-11-15 06:13:20\t                    \trwxr-xr-x\tdocs/",
            "2023-11-15 06:13:20\t18446744073709551615\trw-r-----\tdocs/large.bin",
            "                   \t                   7\t         \t報告\\n二\\t三\\r.txt",
            "                   \t                    \t         \tway/",
            "",
        ];
        assert_eq!(text(&rows(), LINUX), expected.join("\n"));
        // Nobody knows anything about these, and there are as many columns nevertheless.
        let bare = Row::new("a", &Entry::new("a", Kind::Dir));
        assert_eq!(text(&[bare], LINUX), "\t\t\ta/\n");
        // A time that no calendar has is none.
        let odd = Entry {
            modified: Some(i64::MAX),
            ..Entry::new("a", Kind::File)
        };
        assert_eq!(text(&[Row::new("a", &odd)], LINUX), "\t0\t\ta\n");
    }

    #[test]
    fn windows_has_its_own_lines() {
        let windows = Style {
            is_detailed: true,
            separator: '\\',
            is_for_windows: true,
        };
        let folder = Entry {
            attributes: Some(0x10),
            ..Entry::new("docs", Kind::Dir)
        };
        let file = Entry {
            size: 12,
            attributes: Some(0x23),
            ..Entry::new("a.txt", Kind::File)
        };
        let rows = [Row::new("docs", &folder), Row::new("docs/a.txt", &file)];
        let expected = "\u{FEFF}\t  \tD  \tdocs\\\r\n\t12\tRHA\tdocs\\a.txt\r\n";
        assert_eq!(text(&rows, windows), expected);
    }
}
