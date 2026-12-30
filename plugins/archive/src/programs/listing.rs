//! Understands what 7-Zip and unrar write about the contents of an archive.

use super::find::Kind;
use crate::tree::ITEMS;
use jiff::civil::DateTime;
use std::{
    io::{self, BufRead},
    sync::Arc,
};

#[derive(Debug, Clone, Default, PartialEq)]
pub enum What {
    #[default]
    File,
    Folder,
    /// A symbolic link, if the listing says where it leads.
    Link(Option<String>),
    /// The same as another file, which has this name.
    Same(String),
    Other,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    /// As the program writes it. Some formats have no names.
    pub name: Option<String>,
    pub what: What,
    pub size: Option<u64>,
    pub modified: Option<DateTime>,
    pub created: Option<DateTime>,
    pub accessed: Option<DateTime>,
    /// Whether the time is in UTC, although others of this format are not.
    pub is_utc: bool,
    pub mode: Option<u32>,
    /// Those of Windows.
    pub attributes: Option<u32>,
    pub owner: Option<Arc<str>>,
    pub group: Option<Arc<str>>,
    pub is_encrypted: bool,
    pub checksum: Option<u32>,
    /// It is not certain what comes out for it if everything is unpacked at once.
    pub is_odd: bool,
}

#[derive(Debug, Default, PartialEq)]
pub struct Listed {
    /// What the program calls it, such as `Rar5` or `RAR 5`.
    pub format: String,
    pub is_solid: bool,
    pub items: Vec<Found>,
    /// What is wrong with the archive.
    pub problems: Vec<String>,
}

pub fn read(kind: Kind, source: impl BufRead) -> io::Result<Listed> {
    match kind {
        Kind::SevenZip => read_7z(source),
        Kind::Unrar => read_unrar(source),
    }
}

/// Calls `each` with every line.
fn for_lines(
    mut source: impl BufRead,
    mut each: impl FnMut(&str) -> io::Result<()>,
) -> io::Result<()> {
    let mut line = Vec::new();
    while source.read_until(b'\n', &mut line)? > 0 {
        let text = String::from_utf8_lossy(&line);
        let text = text.strip_suffix('\n').unwrap_or(&text);
        each(text.strip_suffix('\r').unwrap_or(text))?;
        line.clear();
    }
    Ok(())
}

fn too_many() -> io::Error {
    io::Error::other("there are too many files and folders")
}

/// `2026-12-23 23:11:25`, with or without a fraction.
fn time(text: &str) -> Option<DateTime> {
    text.replace(',', ".").parse().ok()
}

/// Permissions as in `-rw-r--r--`, and the letter in front of them.
fn mode(text: &str) -> Option<(char, u32)> {
    let text = text.split(' ').find(|text| text.len() == 10)?;
    let (kind, rest) = text.split_at_checked(1)?;
    let mut mode = 0;
    for (index, letter) in rest.chars().enumerate() {
        let is_set = match letter {
            '-' | 'S' | 'T' => false,
            'r' | 'w' | 'x' | 's' | 't' => true,
            _ => return None,
        };
        mode |= u32::from(is_set) << (8 - index);
    }
    Some((kind.chars().next()?, mode))
}

/// The letters that both programs have for attributes of Windows, and their numbers.
const LETTERS: [(char, u32); 12] = [
    ('R', 0x1),
    ('H', 0x2),
    ('S', 0x4),
    ('D', 0x10),
    ('A', 0x20),
    ('N', 0x80),
    ('T', 0x100),
    ('L', 0x400),
    ('C', 0x800),
    ('O', 0x1000),
    ('I', 0x2000),
    ('E', 0x4000),
];

impl Found {
    /// Attributes of Windows have one letter each.
    fn set_attributes(&mut self, text: &str) -> Option<char> {
        let mode = mode(text);
        self.mode = mode.map(|(_, mode)| mode);
        if mode.is_none() {
            let known = |letter| LETTERS.iter().find(|(known, _)| *known == letter);
            let bits = text.chars().filter_map(known).map(|(_, bit)| bit);
            self.attributes = Some(bits.fold(0, |all, bit| all | bit));
        }
        mode.map(|(kind, _)| kind)
    }
}

/// What 7-Zip writes about an item, line by line.
#[derive(Default)]
struct Lines {
    found: Found,
    /// The letter in front of the permissions.
    kind: Option<char>,
    is_folder: bool,
    is_link: bool,
    target: String,
    is_empty: bool,
    /// Old versions write names with line breaks as they are.
    is_name: bool,
}

impl Lines {
    fn new() -> Self {
        Self {
            is_empty: true,
            ..Self::default()
        }
    }

    fn add(&mut self, format: &str, key: &str, value: &str) {
        self.is_empty = false;
        self.is_name = key == "Path";
        let found = &mut self.found;
        match key {
            "Path" => found.name = Some(value.to_owned()),
            "Folder" => self.is_folder = value == "+",
            "Size" => found.size = value.parse().ok(),
            "Modified" => {
                found.is_utc = value.ends_with('Z');
                found.modified = time(value.trim_end_matches('Z'));
            }
            "Created" => found.created = time(value.trim_end_matches('Z')),
            "Accessed" => found.accessed = time(value.trim_end_matches('Z')),
            "User" if !value.is_empty() => found.owner = Some(value.into()),
            "Group" if !value.is_empty() => found.group = Some(value.into()),
            "Attributes" | "Mode" if !value.is_empty() => {
                self.kind = found.set_attributes(value);
                let windows = value.split(' ').next().unwrap_or_default();
                let is_windows = self.kind.is_none() || windows.len() != 10;
                self.is_folder |= is_windows && windows.contains('D');
                self.is_link |= is_windows && windows.contains('L');
            }
            "Encrypted" => found.is_encrypted = value == "+",
            "CRC" if matches!(format, "Rar" | "Rar5" | "Arj" | "zip") => {
                found.checksum = u32::from_str_radix(value, 16).ok();
            }
            // Zip archives have other times as well, which are right everywhere.
            "Characteristics" if format == "zip" => {
                found.is_utc |= value.contains("NTFS") || value.contains("UT:");
            }
            "Symbolic Link" if !value.is_empty() => {
                self.is_link = true;
                self.target = value.to_owned();
            }
            "Hard Link" | "Copy Link" if !value.is_empty() => {
                found.what = What::Same(value.to_owned());
                found.is_odd = true;
            }
            "Alternate Stream" if value == "+" => {
                found.what = What::Other;
                found.is_odd = true;
            }
            _ => {}
        }
    }

    fn finish(self, format: &str) -> Found {
        let mut found = self.found;
        if found.what != What::File {
            return found;
        }
        if self.is_link || self.kind == Some('l') {
            // In some formats, this is what the file contains.
            found.is_odd = format == "Rar5";
            found.what = What::Link(Some(self.target).filter(|target| !target.is_empty()));
        } else if self.is_folder || self.kind == Some('d') {
            found.what = What::Folder;
        } else if self.kind.is_some_and(|kind| "bcps".contains(kind)) {
            found.what = What::Other;
        }
        found
    }
}

fn read_7z(source: impl BufRead) -> io::Result<Listed> {
    let mut listed = Listed::default();
    let mut lines = Lines::new();
    let mut is_list = false;
    let mut is_problem = false;
    let mut is_comment = false;
    for_lines(source, |line| {
        if is_comment {
            is_comment = line != "}";
            return Ok(());
        }
        if line == "{" {
            is_comment = true;
            return Ok(());
        }
        let pair = line.split_once(" =");
        let pair = pair.map(|(key, value)| (key, value.strip_prefix(' ').unwrap_or(value)));
        if is_list {
            match pair {
                Some((key, value)) => lines.add(&listed.format, key, value),
                None if line.is_empty() && !lines.is_empty => {
                    let lines = std::mem::replace(&mut lines, Lines::new());
                    listed.items.push(lines.finish(&listed.format));
                }
                None => {
                    if let Some(name) = lines.found.name.as_mut().filter(|_| lines.is_name) {
                        name.push('\n');
                        name.push_str(line);
                    }
                }
            }
            return match listed.items.len() > ITEMS {
                true => Err(too_many()),
                false => Ok(()),
            };
        }
        match (line, pair) {
            ("ERRORS:" | "WARNINGS:", _) => is_problem = true,
            ("----------", _) => is_list = true,
            // If there is an archive in the archive, the last one is what is listed.
            (_, Some(("Type", value))) => {
                listed.format = value.to_owned();
                listed.is_solid = false;
            }
            (_, Some(("Solid", value))) => listed.is_solid = value == "+",
            (_, None) if is_problem && !line.is_empty() => {
                listed.problems.push(line.trim().to_owned());
            }
            _ => is_problem = false,
        }
        Ok(())
    })?;
    if !lines.is_empty {
        listed.items.push(lines.finish(&listed.format));
    }
    Ok(listed)
}

fn read_unrar(source: impl BufRead) -> io::Result<Listed> {
    let mut listed = Listed::default();
    let mut found: Option<Found> = None;
    // A name can have several lines.
    let mut is_name = false;
    // Whether the last file goes on in the next volume, and this is the rest of it.
    let mut goes_on = false;
    let mut is_rest = false;
    for_lines(source, |line| {
        let pair = line.split_once(": ");
        let pair = pair.map(|(key, value)| (key.trim_start(), value));
        let pair =
            pair.filter(|(key, _)| line.find(key) == Some(12_usize.saturating_sub(key.len())));
        match (&mut found, pair) {
            (_, Some(("Name", name))) => {
                if goes_on {
                    is_rest = true;
                    goes_on = false;
                } else {
                    let new = Found {
                        name: Some(name.to_owned()),
                        ..Found::default()
                    };
                    is_rest = false;
                    listed.items.extend(found.replace(new));
                }
                is_name = true;
            }
            (None, _) => {
                if let Some(details) = line.strip_prefix("Details: ") {
                    let mut details = details.split(", ");
                    if listed.format.is_empty() {
                        listed.format = details.next().unwrap_or_default().to_owned();
                    }
                    listed.is_solid = details.any(|detail| detail == "solid");
                }
            }
            (Some(found), Some(("Type", value))) => {
                is_name = false;
                match value {
                    _ if is_rest => {}
                    "File" => {}
                    "Directory" => found.what = What::Folder,
                    "Hard link" | "File reference" => found.what = What::Same(String::new()),
                    _ if value.contains("link") || value.contains("junction") => {
                        found.what = What::Link(None);
                    }
                    _ => found.what = What::Other,
                }
            }
            (Some(found), _) if is_name && !is_rest => {
                let name = found.name.get_or_insert_default();
                name.push('\n');
                name.push_str(line);
            }
            (Some(_), _) if is_name => {}
            (Some(found), Some((key, value))) => match key {
                "Target" => match &mut found.what {
                    What::Same(target) => *target = value.to_owned(),
                    What::Link(target) => *target = Some(value.to_owned()),
                    _ => {}
                },
                "Size" => found.size = value.parse().ok(),
                "Ratio" => goes_on = matches!(value, "-->" | "<->"),
                "mtime" => found.modified = time(value),
                "ctime" => found.created = time(value),
                "atime" => found.accessed = time(value),
                "Unix owner" => {
                    let (user, group) = value.split_once(':').unwrap_or((value, ""));
                    let text = |text: &str| (!text.is_empty()).then(|| text.into());
                    (found.owner, found.group) = (text(user), text(group));
                }
                "Attributes" => {
                    found.set_attributes(value);
                }
                "CRC32" => found.checksum = u32::from_str_radix(value, 16).ok(),
                "Flags" => found.is_encrypted |= value.contains("encrypted"),
                _ => {}
            },
            _ => {}
        }
        match listed.items.len() > ITEMS {
            true => Err(too_many()),
            false => Ok(()),
        }
    })?;
    listed.items.extend(found);
    Ok(listed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(listed: &Listed) -> Vec<&str> {
        let names = listed.items.iter();
        names
            .map(|item| item.name.as_deref().unwrap_or("-"))
            .collect()
    }

    #[test]
    fn listings_of_7zip_are_understood() {
        let text = "
7-Zip (z) 26.06 (x64) : Copyright (c) 1999-2026 Igor Pavlov : 2026-11-06

Listing archive: a.rar

--
Path = a.rar
Type = Rar5
ERRORS:
Unexpected end of archive
Physical Size = 300
Solid = +
Comment = 
{
----------

Path = not a file
}

----------
Path = 資料/a = b.txt
Folder = -
Size = 6
Modified = 2026-12-23 23:11:25.272549655
Created = 2026-12-01 10:00:00
Accessed = 
User = alice
Group = 
Attributes =  -rwSr-x--t
Encrypted = +
CRC = B61F1169

Path = link
Folder = -
Size = 5
Modified = 2026-12-23 23:11:25
Attributes =  lrwxrwxrwx
Symbolic Link = a.txt
Hard Link = 

Path = again
Size = 6
Attributes = RHA
Hard Link = 資料/a = b.txt

Path = new
line
Folder = +
Attributes = D drwxr-xr-x

Errors: 1
";
        let listed = read(Kind::SevenZip, text.as_bytes()).unwrap();
        assert_eq!(
            names(&listed),
            ["資料/a = b.txt", "link", "again", "new\nline"]
        );
        assert_eq!((&*listed.format, listed.is_solid), ("Rar5", true));
        assert_eq!(listed.problems, ["Unexpected end of archive"]);
        let file = &listed.items[0];
        assert_eq!((file.size, file.mode), (Some(6), Some(0o651)));
        assert_eq!(file.checksum, Some(0xB61F_1169));
        assert!(file.is_encrypted && file.what == What::File && !file.is_odd);
        let time = file.modified.unwrap().to_string();
        assert_eq!(time, "2026-12-23T23:11:25.272549655");
        let time = file.created.unwrap().to_string();
        assert_eq!(
            (time.as_str(), file.accessed),
            ("2026-12-01T10:00:00", None)
        );
        assert_eq!((file.owner.as_deref(), &file.group), (Some("alice"), &None));
        assert_eq!(file.attributes, None);
        let link = &listed.items[1];
        assert_eq!(link.what, What::Link(Some("a.txt".into())));
        assert!(link.is_odd);
        let again = &listed.items[2];
        assert_eq!(again.what, What::Same("資料/a = b.txt".into()));
        assert_eq!(again.attributes, Some(0x23));
        assert!(again.is_odd);
        assert_eq!(listed.items[3].what, What::Folder);
        assert_eq!(listed.items[3].mode, Some(0o755));
    }

    #[test]
    fn single_files_need_no_name() {
        let text = "--\nPath = a.Z\nType = Z\n\n----------\nSize = \nPacked Size = 7\n\n";
        let listed = read(Kind::SevenZip, text.as_bytes()).unwrap();
        assert_eq!(listed.items, [Found::default()]);
    }

    #[test]
    fn listings_of_unrar_are_understood() {
        let text = "
UNRAR 7.00 freeware      Copyright (c) 1993-2024 Alexander Roshal

Archive: split.part1.rar
Details: RAR 5, solid, volume 1

        Name: 資料/a: b
second line
        Type: File
        Size: 205000
 Packed size: 102310
       Ratio: -->
       mtime: 2016-05-24 11:42:37,000000000
       ctime: 2016-05-23 11:42:37,000000000
       atime: 2016-05-25 11:42:37,000000000
  Attributes: -rw-rw-r--
  Unix owner: alice:staff
  Pack-CRC32: 11111111
     Host OS: Unix
 Compression: RAR 5.0(v50) -m0 -md=128k
       Flags: encrypted 


Archive: split.part2.rar
Details: RAR 5, volume 2

        Name: 資料/a: b
second line
        Type: File
        Size: 205000
       Ratio: <->
  Pack-CRC32: 22222222


Archive: split.part3.rar
Details: RAR 5, volume 3

        Name: 資料/a: b
second line
        Type: File
        Size: 205000
       Ratio: <--
       CRC32: 860D67D3

        Name: same.txt
        Type: File reference
      Target: other.txt
        Size: 2048
       Ratio: 0%
  Attributes: ..A..HR

        Name: junction
        Type: NTFS junction point
      Target: /??/C:/x

        Name: sub
        Type: Directory
";
        let listed = read(Kind::Unrar, text.as_bytes()).unwrap();
        let expected = ["資料/a: b\nsecond line", "same.txt", "junction", "sub"];
        assert_eq!(names(&listed), expected);
        assert_eq!((&*listed.format, listed.is_solid), ("RAR 5", true));
        let file = &listed.items[0];
        assert_eq!((file.size, file.mode), (Some(205_000), Some(0o664)));
        assert_eq!(file.checksum, Some(0x860D_67D3));
        assert!(file.is_encrypted);
        let times = [file.created, file.accessed].map(|time| time.unwrap().day());
        assert_eq!(times, [23, 25]);
        let owners = [&file.owner, &file.group].map(|name| name.as_deref().unwrap());
        assert_eq!(owners, ["alice", "staff"]);
        let same = &listed.items[1];
        assert_eq!(same.what, What::Same("other.txt".into()));
        assert_eq!(same.attributes, Some(0x23));
        assert_eq!(listed.items[2].what, What::Link(Some("/??/C:/x".into())));
        assert_eq!(listed.items[3].what, What::Folder);
    }
}
