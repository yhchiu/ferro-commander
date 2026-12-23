//! Finds fonts of the computer for writing systems ours do not cover.
//!
//! Fonts for Chinese are too large to bring along, and every computer that needs
//! one has it.

use egui::FontData;
use fontdb::{Database, FaceInfo, Style, Weight};
use std::sync::Arc;
use ttf_parser::Face;

/// One character each for traditional and simplified Chinese, Japanese, Korean,
/// Thai, Hebrew, Arabic, Hindi and symbols.
const SAMPLES: &[char] = &['體', '简', 'か', '한', 'ก', 'א', 'ع', 'ह', '⌘', '✓'];

/// Families that look good next to ours, best first. Others are fine too.
const PREFERRED: &[&str] = &[
    "Noto Sans CJK TC",
    "Noto Sans TC",
    "Source Han Sans TC",
    "Microsoft JhengHei UI",
    "Microsoft JhengHei",
    "PingFang TC",
    "Noto Sans CJK SC",
    "Microsoft YaHei UI",
    "Microsoft YaHei",
    "WenQuanYi Micro Hei",
    "WenQuanYi Zen Hei",
    "Meiryo UI",
    "Meiryo",
    "Yu Gothic",
    "Malgun Gothic",
    "Segoe UI",
    "Leelawadee UI",
    "Nirmala UI",
    "Segoe UI Symbol",
    "Noto Sans",
    "DejaVu Sans",
];

/// Takes a moment, because it looks at every font.
pub fn find() -> Vec<(String, FontData)> {
    let mut database = Database::new();
    database.load_system_fonts();
    let mut candidates: Vec<_> = database
        .faces()
        .filter(|face| face.style == Style::Normal && !face.monospaced)
        .map(|face| (rank(face), face.id))
        .collect();
    candidates.sort();

    let mut missing = SAMPLES.to_vec();
    let mut chosen = Vec::new();
    for (_, id) in candidates {
        let covers = database.with_face_data(id, |data, index| {
            let face = Face::parse(data, index).ok()?;
            let before = missing.len();
            missing.retain(|&sample| face.glyph_index(sample).is_none());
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
        .into_iter()
        .filter_map(|id| {
            // SAFETY: only wrong if someone changes a font file in place while
            // the program runs. Installers replace the file instead.
            let (data, index) = unsafe { database.make_shared_face_data(id) }?;
            // The fonts stay until the program ends.
            let data: &'static Arc<_> = Box::leak(Box::new(data));
            let mut font = FontData::from_static(data.as_ref().as_ref());
            font.index = index;
            let name = database.face(id)?.post_script_name.clone();
            Some((format!("system-{name}"), font))
        })
        .collect()
}

/// Lower is better.
fn rank(face: &FaceInfo) -> (usize, bool, u16) {
    let position = PREFERRED
        .iter()
        .position(|name| face.families.iter().any(|(family, _)| family == name));
    let is_serif = face
        .families
        .iter()
        .any(|(family, _)| family.contains("Serif"));
    (
        position.unwrap_or(PREFERRED.len()),
        is_serif,
        face.weight.0.abs_diff(Weight::NORMAL.0),
    )
}
