//! Files that are cut into numbered parts, such as `film.mkv.001`, and the small file next
//! to them that tells what they were.

use crate::encoding::detect;
use encoding_rs::UTF_8;
use ferro_vfs::{Entry, names};
use std::collections::BTreeMap;

/// A file is not cut into more parts than this.
pub const MOST: u64 = 9999;

/// The ending of the file that tells about the parts.
const NOTES: &str = ".crc";

/// How many parts a file has. An empty one has one part.
pub fn count(size: u64, part: u64) -> u64 {
    size.div_ceil(part.max(1)).max(1)
}

/// The name of a part. They count from one.
pub fn part_name(name: &str, number: u64) -> String {
    format!("{name}.{number:03}")
}

pub fn notes_name(name: &str) -> String {
    format!("{name}{NOTES}")
}

/// Turns the name of a part into that of the file and the number.
pub fn split_name(name: &str) -> Option<(&str, u64)> {
    let (name, number) = name.rsplit_once('.')?;
    let is_number = number.len() >= 3 && number.bytes().all(|byte| byte.is_ascii_digit());
    let number = is_number.then(|| number.parse().ok())??;
    (!name.is_empty()).then_some((name, number))
}

/// The name that all parts begin with, for a part or for the file that tells about them.
pub fn whole_name(name: &str) -> Option<&str> {
    if let Some((name, _)) = split_name(name) {
        return Some(name);
    }
    let end = name.len().checked_sub(NOTES.len())?;
    let is_notes = |ending: &str| ending.eq_ignore_ascii_case(NOTES);
    (end > 0 && name.get(end..).is_some_and(is_notes)).then(|| &name[..end])
}

/// What was cut into parts, as far as it is known. The file with it is the same as that of
/// Total Commander and Double Commander.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Whole {
    pub name: Option<String>,
    pub size: Option<u64>,
    /// Hexadecimal, in lower case.
    pub crc32: Option<String>,
}

impl Whole {
    pub fn write(&self) -> Vec<u8> {
        let size = self.size.map(|size| size.to_string());
        let crc32 = self.crc32.as_ref().map(|value| value.to_uppercase());
        let fields = [
            ("filename", self.name.clone()),
            ("size", size),
            ("crc32", crc32),
        ];
        let fields = fields.into_iter();
        let lines = fields.filter_map(|(key, value)| Some(format!("{key}={}\r\n", value?)));
        lines.collect::<String>().into_bytes()
    }

    pub fn read(data: &[u8]) -> Self {
        let (encoding, mark) = detect(data);
        let text = if encoding == UTF_8 {
            names::decode(&data[mark..])
        } else {
            encoding
                .decode_without_bom_handling(&data[mark..])
                .0
                .into_owned()
        };
        let mut whole = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim().to_ascii_lowercase().as_str() {
                "filename" => whole.name = is_name(value).then(|| value.to_owned()),
                "size" => whole.size = value.parse().ok(),
                "crc32" => {
                    let number = u32::from_str_radix(value, 16).ok();
                    whole.crc32 = number.map(|number| format!("{number:08x}"));
                }
                _ => {}
            }
        }
        whole
    }
}

/// Whether this is only a name. Nobody shall write to other folders with it.
fn is_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..") && !name.contains(['/', '\\', ':', '\0'])
}

/// The parts of a file in a folder, in their order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parts {
    Found(Vec<Entry>),
    /// This one is not there, although later ones are.
    Missing(String),
}

/// Finds the parts of the file `name`. With its size, more of them do not matter, which can
/// be left from another file.
pub fn find<'a>(
    entries: impl IntoIterator<Item = &'a Entry>,
    name: &str,
    size: Option<u64>,
) -> Parts {
    let mut numbered = BTreeMap::<u64, &Entry>::new();
    for entry in entries {
        if entry.kind.is_dir_like() {
            continue;
        }
        if let Some((other, number)) = split_name(&entry.name)
            && other == name
        {
            let known = numbered.entry(number).or_insert(entry);
            if entry.name.len() < known.name.len() {
                *known = entry;
            }
        }
    }
    let mut parts = Vec::new();
    let mut done = 0;
    // Some programs count from zero.
    let first = u64::from(!numbered.contains_key(&0));
    for (number, (found, entry)) in (first..).zip(numbered) {
        if !parts.is_empty() && size == Some(done) {
            break;
        }
        if found != number {
            return Parts::Missing(part_name(name, number));
        }
        done += entry.size;
        parts.push(entry.clone());
    }
    if parts.is_empty() {
        return Parts::Missing(part_name(name, first));
    }
    Parts::Found(parts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferro_vfs::Kind;

    #[test]
    fn parts_have_numbers() {
        assert_eq!([0, 1, 10, 11].map(|size| count(size, 10)), [1, 1, 1, 2]);
        assert_eq!(part_name("a.zip", 7), "a.zip.007");
        assert_eq!(part_name("a.zip", 1234), "a.zip.1234");
        assert_eq!(split_name("a.zip.007"), Some(("a.zip", 7)));
        assert_eq!(split_name("a.1234"), Some(("a", 1234)));
        for name in [
            "a.zip",
            "a.07",
            ".001",
            "001",
            "a.0x1",
            "a.",
            "a.99999999999999999999",
        ] {
            assert_eq!(split_name(name), None, "{name}");
        }
        assert_eq!(whole_name("a.zip.002"), Some("a.zip"));
        assert_eq!(whole_name("a.CRC"), Some("a"));
        assert_eq!(whole_name(".crc"), None);
        assert_eq!(whole_name("中文"), None);
    }

    #[test]
    fn notes_are_read_again() {
        let whole = Whole {
            name: Some("片 1=2.mkv".into()),
            size: Some(5_000_000_000),
            crc32: Some("00ab12ef".into()),
        };
        let text = "filename=片 1=2.mkv\r\nsize=5000000000\r\ncrc32=00AB12EF\r\n";
        assert_eq!(whole.write(), text.as_bytes());
        assert_eq!(Whole::read(text.as_bytes()), whole);
        let (big5, ..) = encoding_rs::BIG5.encode("filename=檔案管理員的影片.mkv\nsize=x\n");
        let read = Whole::read(&big5);
        assert_eq!(read.name.as_deref(), Some("檔案管理員的影片.mkv"));
        assert_eq!((read.size, read.crc32), (None, None));
    }

    #[test]
    fn notes_do_not_lead_to_other_folders() {
        for name in ["../a", "/etc/a", "..", "C:\\a", "..\\a", "C:a", ""] {
            let text = format!("filename={name}\n");
            assert_eq!(Whole::read(text.as_bytes()).name, None, "{name}");
        }
    }

    #[test]
    fn parts_are_found_in_their_order() {
        let entry = |name: &str| {
            let mut entry = Entry::new(name, Kind::File);
            entry.size = 10;
            entry
        };
        let names = |names: &[&str], size| {
            let entries: Vec<_> = names.iter().map(|name| entry(name)).collect();
            match find(&entries, "a", size) {
                Parts::Found(parts) => parts.into_iter().map(|part| part.name).collect(),
                Parts::Missing(name) => vec!["missing".to_owned(), name],
            }
        };
        let all = ["a.002", "a.001", "b.001", "a.003", "a.crc", "a"];
        assert_eq!(names(&all, None), ["a.001", "a.002", "a.003"]);
        assert_eq!(names(&all, Some(20)), ["a.001", "a.002"]);
        assert_eq!(names(&["a.001", "a.000"], None), ["a.000", "a.001"]);
        assert_eq!(names(&["a.001", "a.003"], None), ["missing", "a.002"]);
        assert_eq!(names(&["a.001", "a.003"], Some(10)), ["a.001"]);
        assert_eq!(names(&["a.002"], None), ["missing", "a.001"]);
        assert_eq!(names(&["a.crc"], None), ["missing", "a.001"]);
        assert_eq!(names(&["a.0001", "a.001"], None), ["a.001"]);
    }
}
