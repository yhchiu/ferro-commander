//! Finds fonts of the computer for writing systems ours do not cover.
//!
//! Fonts for Chinese are too large to bring along, and every computer that needs
//! one has it.

use egui::FontData;
use fontdb::{Database, FaceInfo, ID, Style, Weight};
use std::sync::Arc;
use ttf_parser::Face;

/// Characters of every writing system that Windows or Debian have fonts for.
/// The first font that has one of them is taken.
const SAMPLES: &[char] = &[
    // Chinese: traditional, simplified, rare characters, those of Hong Kong, and
    // the letters for the pronunciation. Japanese and Korean.
    '體', '简', '㐀', '𠀀', '𠮷', '㗎', 'ㄅ', '⺀', 'か', 'ｱ', '한', 'ᄀ', '，',
    // South and southeast Asia.
    'ह', 'ক', 'ਕ', 'ક', 'କ', 'க', 'క', 'ಕ', 'ക', 'ක', 'ก', 'ກ', 'က', 'ក', 'ཀ', 'ꦲ', 'ᬓ', 'ᮊ', 'ᜀ',
    'ꨀ', 'ᥐ', 'ᦀ', 'ᱚ', 'ꯀ', 'ᤁ', 'ᨀ', // West Asia and Europe.
    'א', 'ع', 'پ', 'ے', 'ܐ', 'ހ', 'ა', 'Ա', 'ᚠ', 'ᚁ', 'Ⲁ', 'Ⰰ', '𐌰',
    // Africa, America and the rest of Asia.
    'አ', 'ⴰ', 'ߊ', 'ꔀ', '𞤀', 'Ꭰ', 'ᐁ', 'ᠠ', 'ꡀ', 'ꀀ', 'ꓐ', '𒀀', '𓀀', // Symbols.
    '⌘', '✓', '─', '█', '░', '①', 'ⅷ', '⇄', '∑', '⊢', '⟨', '𝐀', '♠', '♪', '𝄞', '⠿', '␀', '₿', '₺',
    // Emojis of the last years, oldest first.
    '🥰', '🫠', '🪿', '🫩',
];

/// Families that look good next to ours, best first. Others are fine too.
const PREFERRED: &[&str] = &[
    "Segoe UI",
    "Leelawadee UI",
    "Nirmala UI",
    "Segoe UI Symbol",
    "Segoe UI Emoji",
    "Noto Sans",
    "DejaVu Sans",
];

/// Where Chinese characters look different, although they are the same ones for
/// the computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Region {
    Taiwan,
    HongKong,
    China,
    Japan,
    Korea,
}

impl Region {
    /// The region of a language as the system calls it, for example `ja-JP`.
    pub fn of(locale: &str) -> Self {
        let locale = locale.to_ascii_lowercase();
        let mut parts = locale.split(['-', '_', '.', '@']);
        match parts.next() {
            Some("ja") => return Self::Japan,
            Some("ko") => return Self::Korea,
            Some("zh") => {}
            _ => return Self::Taiwan,
        }
        let mut region = Self::Taiwan;
        for part in parts {
            match part {
                "hk" | "mo" => return Self::HongKong,
                "hans" | "cn" | "sg" => region = Self::China,
                _ => {}
            }
        }
        region
    }

    /// Families for the region, best first.
    fn families(self) -> &'static [&'static str] {
        match self {
            Self::Taiwan => &[
                "Noto Sans CJK TC",
                "Noto Sans TC",
                "Source Han Sans TC",
                "Microsoft JhengHei UI",
                "Microsoft JhengHei",
                "PingFang TC",
            ],
            Self::HongKong => &[
                "Noto Sans CJK HK",
                "Noto Sans HK",
                "Source Han Sans HK",
                "PingFang HK",
            ],
            Self::China => &[
                "Noto Sans CJK SC",
                "Noto Sans SC",
                "Source Han Sans SC",
                "Microsoft YaHei UI",
                "Microsoft YaHei",
                "PingFang SC",
                "WenQuanYi Micro Hei",
                "WenQuanYi Zen Hei",
            ],
            Self::Japan => &[
                "Noto Sans CJK JP",
                "Noto Sans JP",
                "Source Han Sans",
                "Yu Gothic UI",
                "Meiryo UI",
                "Meiryo",
                "Yu Gothic",
                "MS UI Gothic",
                "IPAexGothic",
                "IPAGothic",
            ],
            Self::Korea => &[
                "Noto Sans CJK KR",
                "Noto Sans KR",
                "Source Han Sans K",
                "Malgun Gothic",
                "NanumGothic",
            ],
        }
    }

    /// All preferred families, those of the region first.
    fn preferred(self) -> Vec<&'static str> {
        use Region::*;
        let mut order = vec![self];
        // Hong Kong uses the same characters as Taiwan, and a few more.
        let others = [Taiwan, HongKong, China, Japan, Korea];
        order.extend(others.into_iter().filter(|&other| other != self));
        let families = order.into_iter().flat_map(Self::families);
        families.chain(PREFERRED).copied().collect()
    }
}

/// Takes a moment, because it looks at every font.
pub fn find(region: Region) -> Vec<(String, FontData)> {
    let mut database = Database::new();
    database.load_system_fonts();
    let chosen = choose(&database, region).into_iter();
    // Not only the name of the font: several files can have the same one.
    let open = |id| Some((format!("system-{id}"), open(&mut database, id)?));
    chosen.filter_map(open).collect()
}

/// Opens a font without reading it into memory. It stays open until the program ends.
pub fn open(database: &mut Database, id: ID) -> Option<FontData> {
    // SAFETY: only wrong if someone changes a font file in place while the program runs.
    // Installers replace the file instead.
    let (data, index) = unsafe { database.make_shared_face_data(id) }?;
    let data: &'static Arc<_> = Box::leak(Box::new(data));
    let mut font = FontData::from_static(data.as_ref().as_ref());
    font.index = index;
    Some(font)
}

/// The best font for every sample that any font has.
fn choose(database: &Database, region: Region) -> Vec<ID> {
    let preferred = region.preferred();
    let mut candidates: Vec<_> = database
        .faces()
        .filter(|face| face.style == Style::Normal)
        .map(|face| (rank(face, &preferred), face.id))
        .collect();
    candidates.sort();

    let mut missing = SAMPLES.to_vec();
    let mut chosen = Vec::new();
    for (_, id) in candidates {
        let covers = database.with_face_data(id, |data, index| {
            let face = Face::parse(data, index).ok()?;
            let before = missing.len();
            missing.retain(|&sample| !draws(&face, sample));
            Some(missing.len() < before)
        });
        if covers.flatten() == Some(true) {
            chosen.push(id);
        }
        if missing.is_empty() {
            break;
        }
    }
    chosen
}

/// Whether a font can draw a character. Some have only a picture in color for it,
/// which would be shown as nothing.
pub fn draws(face: &Face, character: char) -> bool {
    face.glyph_index(character)
        .is_some_and(|glyph| face.glyph_bounding_box(glyph).is_some())
}

/// Lower is better.
fn rank(face: &FaceInfo, preferred: &[&str]) -> (usize, u8, bool, bool, u16) {
    let has = |word: &str| face.families.iter().any(|(name, _)| name.contains(word));
    let position = preferred
        .iter()
        .position(|name| face.families.iter().any(|(family, _)| family == name));
    (
        position.unwrap_or(preferred.len()),
        // It has everything, but as coarse pixels, and its samples have circles.
        u8::from(has("Unifont")) + u8::from(has("Unifont Sample")),
        face.monospaced,
        has("Serif"),
        face.weight.0.abs_diff(Weight::NORMAL.0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sample_is_there_if_any_font_has_it() {
        let mut database = Database::new();
        database.load_system_fonts();
        let missing = |ids: &[ID]| {
            let mut missing = SAMPLES.to_vec();
            for &id in ids {
                database.with_face_data(id, |data, index| {
                    if let Ok(face) = Face::parse(data, index) {
                        missing.retain(|&sample| !draws(&face, sample));
                    }
                });
            }
            missing
        };
        let normal = database.faces().filter(|f| f.style == Style::Normal);
        let all: Vec<_> = normal.map(|face| face.id).collect();
        for region in [Region::Taiwan, Region::Japan] {
            let chosen = choose(&database, region);
            assert_eq!(missing(&chosen), missing(&all));
            assert!(chosen.len() <= SAMPLES.len());
        }
    }

    #[test]
    fn no_font_takes_the_place_of_another() {
        let mut names: Vec<_> = find(Region::Taiwan).into_iter().map(|f| f.0).collect();
        let count = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), count);
    }

    #[test]
    fn every_language_gets_its_own_characters() {
        for (locale, region) in [
            ("zh-TW", Region::Taiwan),
            ("zh_TW.UTF-8", Region::Taiwan),
            ("zh-Hant-TW", Region::Taiwan),
            ("zh", Region::Taiwan),
            ("zh-HK", Region::HongKong),
            ("zh-Hant-MO", Region::HongKong),
            ("zh-CN", Region::China),
            ("zh-Hans-SG", Region::China),
            ("ja-JP", Region::Japan),
            ("ko_KR.UTF-8", Region::Korea),
            ("en-US", Region::Taiwan),
            ("", Region::Taiwan),
        ] {
            assert_eq!(Region::of(locale), region, "{locale}");
        }
    }

    #[test]
    fn fonts_of_the_region_come_first() {
        let best = |region: Region, families: &[&str]| {
            let preferred = region.preferred();
            let mut faces: Vec<_> = families.iter().map(|name| named(name)).collect();
            faces.sort_by_key(|face| rank(face, &preferred));
            faces[0].families[0].0.clone()
        };
        let noto = ["JP", "KR", "SC", "TC", "HK"].map(|end| format!("Noto Sans CJK {end}"));
        let noto = noto.each_ref().map(String::as_str);
        let windows = [
            "Malgun Gothic",
            "Yu Gothic UI",
            "Microsoft YaHei UI",
            "Segoe UI",
            "Arial Unicode MS",
            "Microsoft JhengHei UI",
        ];
        for (region, on_linux, on_windows) in [
            (Region::Taiwan, "Noto Sans CJK TC", "Microsoft JhengHei UI"),
            (
                Region::HongKong,
                "Noto Sans CJK HK",
                "Microsoft JhengHei UI",
            ),
            (Region::China, "Noto Sans CJK SC", "Microsoft YaHei UI"),
            (Region::Japan, "Noto Sans CJK JP", "Yu Gothic UI"),
            (Region::Korea, "Noto Sans CJK KR", "Malgun Gothic"),
        ] {
            assert_eq!(best(region, &noto), on_linux);
            assert_eq!(best(region, &windows), on_windows);
        }
        // Others in a sensible order, too.
        let others = [
            "Unifont Sample",
            "Unifont",
            "Some Mono",
            "Some Serif",
            "Some Sans",
        ];
        assert_eq!(best(Region::Taiwan, &others), "Some Sans");
        assert_eq!(best(Region::Taiwan, &others[..4]), "Some Serif");
        assert_eq!(best(Region::Taiwan, &others[..3]), "Some Mono");
        assert_eq!(best(Region::Taiwan, &others[..2]), "Unifont");
    }

    fn named(family: &str) -> FaceInfo {
        FaceInfo {
            id: ID::dummy(),
            source: fontdb::Source::Binary(Arc::new(Vec::new())),
            index: 0,
            families: vec![(family.into(), fontdb::Language::English_UnitedStates)],
            post_script_name: family.into(),
            style: Style::Normal,
            weight: Weight::NORMAL,
            stretch: fontdb::Stretch::Normal,
            monospaced: family.contains("Mono"),
        }
    }
}
