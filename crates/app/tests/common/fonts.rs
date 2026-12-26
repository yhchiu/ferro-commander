//! Fonts for tests, which are changed copies of the ones that come with the program.

use std::{fs, path::Path};

/// Languages of Windows.
pub const ENGLISH: u16 = 0x0409;
pub const TAIWAN: u16 = 0x0404;
pub const CHINA: u16 = 0x0804;

pub fn inter() -> &'static [u8] {
    include_bytes!("../../assets/fonts/Inter-Regular.ttf")
}

pub fn hack() -> Vec<u8> {
    let fonts = egui::FontDefinitions::default();
    fonts.font_data["Hack"].font.to_vec()
}

fn number(data: &[u8], at: usize, length: usize) -> usize {
    let bytes = data[at..at + length].iter();
    bytes.fold(0, |number, byte| number << 8 | usize::from(*byte))
}

/// A font file taken apart.
pub struct Parts(Vec<([u8; 4], Vec<u8>)>);

impl Parts {
    pub fn of(font: &[u8]) -> Self {
        let count = number(font, 4, 2);
        let tables = (0..count).map(|index| {
            let entry = &font[12 + 16 * index..][..16];
            let (start, length) = (number(entry, 8, 4), number(entry, 12, 4));
            let data = font[start..start + length].to_vec();
            (entry[..4].try_into().unwrap(), data)
        });
        Self(tables.collect())
    }

    pub fn set(mut self, tag: &[u8; 4], data: Vec<u8>) -> Self {
        self.0.retain(|(old, _)| old != tag);
        self.0.push((*tag, data));
        self.0.sort();
        self
    }

    /// Changes two bytes of a table.
    fn put(mut self, tag: &[u8; 4], at: usize, value: u16) -> Self {
        let table = self.0.iter_mut().find(|(old, _)| old == tag).unwrap();
        table.1[at..at + 2].copy_from_slice(&value.to_be_bytes());
        self
    }

    /// The name of the family in some languages.
    pub fn names(self, names: &[(&str, u16)]) -> Self {
        let (mut entries, mut texts) = (Vec::new(), Vec::new());
        // The last one is for printers.
        let printers = (names[0].0, ENGLISH, 6);
        let names = names.iter().map(|(name, language)| (*name, *language, 1));
        let names: Vec<_> = names.chain([printers]).collect();
        for (name, language, purpose) in &names {
            let text: Vec<u8> = name.encode_utf16().flat_map(u16::to_be_bytes).collect();
            // Windows and Unicode.
            for value in [
                3,
                1,
                *language,
                *purpose,
                text.len() as u16,
                texts.len() as u16,
            ] {
                entries.extend(value.to_be_bytes());
            }
            texts.extend(text);
        }
        let mut table = Vec::new();
        for value in [0, names.len() as u16, 6 + entries.len() as u16] {
            table.extend(value.to_be_bytes());
        }
        self.set(b"name", [table, entries, texts].concat())
    }

    pub fn weight(self, weight: u16) -> Self {
        self.put(b"OS/2", 4, weight)
    }

    /// Lines that are higher than usual by this factor.
    pub fn high(self, factor: f32) -> Self {
        let ascent = (2000.0 * factor) as u16;
        let descent = (-500.0 * factor) as i16;
        let parts = self.put(b"hhea", 4, ascent).put(b"hhea", 6, descent as u16);
        parts
            .put(b"OS/2", 68, ascent)
            .put(b"OS/2", 70, descent as u16)
    }

    /// Lets the weight be changed between two values. The letters do not change.
    pub fn weights(self, from: u16, to: u16) -> Self {
        let mut table = Vec::new();
        for value in [1_u16, 0, 16, 2, 1, 20, 0, 8] {
            table.extend(value.to_be_bytes());
        }
        table.extend(b"wght");
        for value in [from, 400, to] {
            table.extend(value.to_be_bytes());
            table.extend([0, 0]);
        }
        table.extend([0, 0, 1, 0]);
        self.set(b"fvar", table)
    }

    /// The file, if it begins at this place of a larger one.
    fn write_at(&self, place: usize) -> Vec<u8> {
        let mut start = 12 + 16 * self.0.len();
        let mut file = vec![0, 1, 0, 0, 0, self.0.len() as u8, 0, 0, 0, 0, 0, 0];
        for (tag, data) in &self.0 {
            file.extend(tag);
            for value in [0, place + start, data.len()] {
                file.extend((value as u32).to_be_bytes());
            }
            start += data.len().next_multiple_of(4);
        }
        for (_, data) in &self.0 {
            file.extend(data);
            file.resize(file.len().next_multiple_of(4), 0);
        }
        file
    }

    pub fn write(&self) -> Vec<u8> {
        self.write_at(0)
    }
}

/// One file with several fonts.
pub fn collection(fonts: &[Parts]) -> Vec<u8> {
    let mut start = 12 + 4 * fonts.len();
    let mut head = b"ttcf\0\x01\0\0\0\0\0".to_vec();
    head.push(fonts.len() as u8);
    let mut rest = Vec::new();
    for font in fonts {
        head.extend((start as u32).to_be_bytes());
        let file = font.write_at(start);
        start += file.len();
        rest.extend(file);
    }
    [head, rest].concat()
}

/// Puts some fonts into a folder: Ferro Sans in two weights, Ferro Mono with high lines and
/// a Chinese name, and one without letters.
pub fn fill(folder: &Path) {
    fs::create_dir_all(folder).unwrap();
    let write = |name: &str, data: Vec<u8>| fs::write(folder.join(name), data).unwrap();
    let sans = |weight| {
        Parts::of(inter())
            .names(&[("Ferro Sans", ENGLISH)])
            .weight(weight)
    };
    write("sans.ttf", sans(400).write());
    write("sans-bold.ttf", sans(700).write());
    let names = [
        ("Ferro Mono", ENGLISH),
        ("鐵等寬", TAIWAN),
        ("铁等宽", CHINA),
    ];
    write(
        "mono.ttf",
        Parts::of(&hack()).names(&names).high(1.4).write(),
    );
    let icons = include_bytes!("../../assets/fonts/Icons-Regular.ttf");
    write(
        "icons.ttf",
        Parts::of(icons).names(&[("Ferro Signs", ENGLISH)]).write(),
    );
}
