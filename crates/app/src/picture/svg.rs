//! Pictures that are made of shapes, and can have any size.
//!
//! Such a file is a program for drawing. Files of a few bytes can ask for more work and
//! memory than any computer has, so both are estimated before anything is drawn.

mod uses;

use flate2::read::GzDecoder;
use fontdb::{Database, Family, Query};
use image::{
    ImageError, ImageReader, ImageResult, RgbaImage,
    error::{DecodingError, ImageFormatHint, LimitError, LimitErrorKind},
};
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg::{
        ClipPath, FontResolver, FontdbResolver, Group, ImageHrefResolver, ImageKind, Mask, Node,
        Options, Paint, Path, Rect, Resolvers, Tree,
        filter::Filter,
        filtra_types::Primitive,
        roxmltree::{Document, ParsingOptions},
    },
};
use std::{
    borrow::Cow,
    io::{Cursor, Read},
    sync::LazyLock,
};

/// As much text as is read. Pictures with a million shapes are smaller.
const TEXT: u64 = 64 << 20;
/// So many shapes, if those that are used several times are counted as often.
const SHAPES: f64 = 1e6;
/// Shapes inside of shapes. Drawing them takes as many calls.
const DEPTH: u32 = 200;
/// Pictures in other formats inside of this one, in pixels.
const EMBEDDED: u64 = 100_000_000;
/// Pixels to work on, more or less. Takes some ten seconds.
const WORK: f64 = 6e9;
/// Whatever it is, it takes as long as so many pixels.
const LEAST: f64 = 1000.0;

/// Whether data that is no picture in another format can be one like this.
pub fn is_vector(data: &[u8]) -> bool {
    let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
    let first = data.iter().find(|byte| !byte.is_ascii_whitespace());
    first == Some(&b'<') || data.starts_with(&[0x1f, 0x8b])
}

/// The fonts of the computer, which are looked for when there is a text in a picture.
static FONTS: LazyLock<FontdbResolver> = LazyLock::new(|| {
    FontdbResolver::new(|| {
        let mut fonts = Database::new();
        fonts.load_system_fonts();
        // The families that stand for a style may not exist here. Any font is better than
        // no text.
        let has = |family| {
            let families = &[family];
            let query = Query {
                families,
                ..Query::default()
            };
            fonts.query(&query).is_some()
        };
        let missing = [Family::Serif, Family::SansSerif, Family::Monospace].map(|f| !has(f));
        let other = ["Noto Sans", "DejaVu Sans", "Segoe UI"];
        let other = other.into_iter().find(|name| has(Family::Name(name)));
        let first = || Some(fonts.faces().next()?.families.first()?.0.clone());
        if let Some(name) = other.map(str::to_owned).or_else(first) {
            if missing[0] {
                fonts.set_serif_family(&name);
            }
            if missing[1] {
                fonts.set_sans_serif_family(&name);
            }
            if missing[2] {
                fonts.set_monospace_family(&name);
            }
        }
        fonts
    })
});

/// The error for what is too large or too complicated.
fn refused() -> ImageError {
    ImageError::Limits(LimitError::from_kind(LimitErrorKind::InsufficientMemory))
}

fn broken(error: impl std::error::Error + Send + Sync + 'static) -> ImageError {
    let format = ImageFormatHint::Name("SVG".into());
    ImageError::Decoding(DecodingError::new(format, error))
}

/// How much is needed to read one. Most drawings take less.
pub fn memory(data: &[u8]) -> u64 {
    let size = data.len() as u64;
    let is_packed = data.starts_with(&[0x1f, 0x8b]);
    let text = if is_packed { 20 * size } else { size };
    30 * text.min(TEXT)
}

pub struct Drawing {
    tree: Tree,
}

impl Drawing {
    /// Fails if it is not one, or too large.
    pub fn read(data: &[u8]) -> ImageResult<Self> {
        let data = match data.starts_with(&[0x1f, 0x8b]) {
            true => {
                let mut text = Vec::new();
                let result = GzDecoder::new(data).take(TEXT + 1).read_to_end(&mut text);
                result?;
                Cow::from(text)
            }
            false => Cow::from(data),
        };
        if data.len() as u64 > TEXT {
            return Err(refused());
        }
        let encoding = ferro_core::encoding::detect(&data).0;
        let text = encoding.decode_with_bom_removal(&data).0;
        let options = Options {
            max_depth: DEPTH,
            ..Options::default()
        };
        let fonts: &dyn FontResolver = &*FONTS;
        let resolvers = Resolvers {
            image_href: images(),
            font: fonts,
        };
        let format = ParsingOptions {
            allow_dtd: true,
            nodes_limit: 2 * SHAPES as u32,
            ..ParsingOptions::default()
        };
        let document = Document::parse_with_options(&text, format).map_err(broken)?;
        if uses::count(&document) > SHAPES {
            return Err(refused());
        }
        let tree = Tree::from_xmltree(&document, &options, &resolvers).map_err(broken)?;
        Ok(Self { tree })
    }

    /// The size that the picture wants to have.
    pub fn size(&self) -> [f32; 2] {
        let size = self.tree.size();
        [size.width(), size.height()]
    }

    /// Draws it so that its longer side has a length in pixels. Fails if this takes too long
    /// or more than `memory` bytes.
    pub fn draw(&self, longest: u32, memory: u64) -> ImageResult<RgbaImage> {
        let [width, height] = self.size();
        let scale = longest.max(1) as f32 / width.max(height);
        let side = |length: f32| ((length * scale).round() as u32).clamp(1, longest.max(1));
        let (columns, rows) = (side(width), side(height));
        let scale = Transform::from_scale(columns as f32 / width, rows as f32 / height);
        let canvas = f64::from(columns) * f64::from(rows);
        let mut costs = Costs {
            filtered: 25.0 * canvas,
            layers: 0.0,
            most: 0.0,
            work: 0.0,
        };
        costs.hold(canvas, |costs| {
            costs.children(self.tree.root(), scale, canvas);
        });
        if costs.work > WORK || costs.most * 4.0 > memory as f64 {
            return Err(refused());
        }
        let mut pixels = Pixmap::new(columns, rows).ok_or_else(refused)?;
        resvg::render(&self.tree, scale, &mut pixels.as_mut());
        let mut data = Vec::with_capacity(pixels.data().len());
        for pixel in pixels.pixels() {
            let color = pixel.demultiply();
            data.extend([color.red(), color.green(), color.blue(), color.alpha()]);
        }
        RgbaImage::from_raw(columns, rows, data).ok_or_else(refused)
    }
}

/// Takes pictures from inside of the file, but no other files, whose names may have been
/// put there by somebody else.
fn images() -> ImageHrefResolver<'static> {
    let default = ImageHrefResolver::default_data_resolver();
    ImageHrefResolver {
        resolve_data: Box::new(move |kind, data, options, resolvers| {
            let reader = ImageReader::new(Cursor::new(&**data)).with_guessed_format();
            let size = reader.ok()?.into_dimensions();
            let is_huge = |(width, height)| u64::from(width) * u64::from(height) > EMBEDDED;
            if size.is_ok_and(is_huge) {
                return None;
            }
            default(kind, data, options, resolvers)
        }),
        resolve_string: Box::new(|_, _, _| None),
    }
}

/// What it takes to draw a picture. Follows how the library does it.
struct Costs {
    /// The largest layer that filters work on.
    filtered: f64,
    /// Pixels in memory at the moment, and the most that there were.
    layers: f64,
    most: f64,
    work: f64,
}

/// How many pixels a place takes.
fn area(place: Option<Rect>, transform: Transform) -> f64 {
    let place = place.and_then(|place| place.transform(transform));
    place.map_or(0.0, |place| {
        f64::from(place.width()) * f64::from(place.height())
    })
}

impl Costs {
    fn is_too_much(&self) -> bool {
        self.work > WORK
    }

    /// Keeps a layer while something is drawn on it.
    fn hold(&mut self, layer: f64, draw: impl FnOnce(&mut Self)) {
        self.layers += layer;
        self.most = self.most.max(self.layers);
        self.work += layer + LEAST;
        if !self.is_too_much() {
            draw(self);
        }
        self.layers -= layer;
    }

    /// `limit` is the size of what it is drawn on. Nothing outside of it costs anything.
    fn group(&mut self, group: &Group, transform: Transform, limit: f64) {
        let transform = transform.pre_concat(group.transform());
        if !group.should_isolate() {
            return self.children(group, transform, limit);
        }
        let place = group.layer_bounding_box().map(|place| place.to_rect());
        let layer = match group.filters().is_empty() {
            true => area(place, transform).min(limit),
            false => area(place, transform).min(self.filtered),
        };
        self.hold(layer, |costs| {
            costs.children(group, transform, layer);
            for filter in group.filters() {
                costs.filter(filter, transform, layer);
            }
            if let Some(clip) = group.clip_path() {
                costs.clip(clip, transform, layer);
            }
            if let Some(mask) = group.mask() {
                costs.mask(mask, transform, layer);
            }
        });
    }

    fn children(&mut self, group: &Group, transform: Transform, limit: f64) {
        for node in group.children() {
            if self.is_too_much() {
                return;
            }
            self.work += LEAST;
            match node {
                Node::Group(group) => self.group(group, transform, limit),
                Node::Text(text) => self.group(text.flattened(), transform, limit),
                Node::Path(path) => self.path(path, transform, limit),
                Node::Image(image) => match image.kind() {
                    ImageKind::SVG(tree) => self.hold(limit, |costs| {
                        costs.children(tree.root(), transform, limit);
                    }),
                    _ => {
                        let size = image.size();
                        let pixels = f64::from(size.width()) * f64::from(size.height());
                        self.hold(pixels, |costs| costs.work += limit);
                    }
                },
            }
        }
    }

    fn path(&mut self, path: &Path, transform: Transform, limit: f64) {
        let covered = area(path.stroke_bounding_box(), transform).min(limit);
        let fill = path.fill().map(|fill| fill.paint());
        let stroke = path.stroke().map(|stroke| stroke.paint());
        for paint in [fill, stroke].into_iter().flatten() {
            self.work += covered + 100.0 * path.data().len() as f64;
            let Paint::Pattern(pattern) = paint else {
                continue;
            };
            // The library draws a tile as a whole, even if it is larger than the picture.
            let (x, y) = transform.pre_concat(pattern.transform()).get_scale();
            let place = pattern.rect();
            let tile = f64::from(place.width() * x) * f64::from(place.height() * y);
            let scale = Transform::from_scale(x, y);
            self.hold(tile, |costs| costs.children(pattern.root(), scale, tile));
        }
    }

    fn filter(&mut self, filter: &Filter, transform: Transform, layer: f64) {
        // The results of some steps are needed for others.
        let steps = filter.nodes();
        self.hold(layer * steps.len() as f64, |costs| {
            for step in steps {
                costs.work += match &step.primitive {
                    Primitive::ConvolveMatrix(matrix) => 4.0 * matrix.kernel.len() as f64 * layer,
                    Primitive::Turbulence(_) => 100.0 * layer,
                    Primitive::Image(root) => {
                        costs.children(root, transform, layer);
                        layer
                    }
                    _ => 10.0 * layer,
                };
            }
        });
    }

    fn clip(&mut self, clip: &ClipPath, transform: Transform, layer: f64) {
        self.hold(layer, |costs| {
            costs.children(clip.root(), transform.pre_concat(clip.transform()), layer);
            if let Some(clip) = clip.clip_path() {
                costs.clip(clip, transform, layer);
            }
        });
    }

    fn mask(&mut self, mask: &Mask, transform: Transform, layer: f64) {
        self.hold(layer, |costs| {
            costs.children(mask.root(), transform, layer);
            if let Some(mask) = mask.mask() {
                costs.mask(mask, transform, layer);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fmt::Write, time::Instant};

    const MEMORY: u64 = 1 << 30;

    fn svg(attributes: &str, content: &str) -> Vec<u8> {
        format!(
            "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' \
             {attributes}>{content}</svg>"
        )
        .into()
    }

    fn draw(data: &[u8], longest: u32) -> ImageResult<RgbaImage> {
        Drawing::read(data)?.draw(longest, MEMORY)
    }

    #[test]
    fn drawings_have_the_size_that_is_wanted() {
        let circle = "<circle cx='10' cy='10' r='10' fill='#c82828'/>";
        let data = svg("width='20' height='40'", circle);
        let drawing = Drawing::read(&data).unwrap();
        assert_eq!(drawing.size(), [20.0, 40.0]);
        for (longest, size) in [(40, (20, 40)), (400, (200, 400)), (1, (1, 1))] {
            let pixels = drawing.draw(longest, MEMORY).unwrap();
            assert_eq!(pixels.dimensions(), size);
        }
        let pixels = drawing.draw(400, MEMORY).unwrap();
        assert_eq!(pixels[(100, 100)].0, [200, 40, 40, 255]);
        assert_eq!(pixels[(100, 300)].0[3], 0);
        // Only the relation between the sides is known.
        let data = svg("viewBox='0 0 3 1'", circle);
        assert_eq!(draw(&data, 300).unwrap().dimensions(), (300, 100));
    }

    #[test]
    fn other_forms_are_read() {
        let content = "<rect width='9' height='9' fill='#00f'/>";
        let plain = svg("width='9' height='9'", content);
        let mut packed = Vec::new();
        let gzip = flate2::read::GzEncoder::new(&*plain, flate2::Compression::default());
        { gzip }.read_to_end(&mut packed).unwrap();
        let text = String::from_utf8(plain.clone()).unwrap();
        let wide: Vec<_> = format!("\u{feff}{text}")
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        for data in [
            &plain,
            &packed,
            &wide,
            &[b"\xef\xbb\xbf \n", &*plain].concat(),
        ] {
            assert_eq!(draw(data, 9).unwrap()[(4, 4)].0, [0, 0, 255, 255]);
        }
        assert!(
            [&*plain, &packed, b"\xef\xbb\xbf\n<?xml"]
                .iter()
                .all(|data| is_vector(data))
        );
        for data in [
            &b""[..],
            b"GIF89a",
            b"<svg",
            b"<html/>",
            b"\x1f\x8b",
            &packed[..40],
        ] {
            assert!(Drawing::read(data).is_err());
        }
    }

    #[test]
    fn no_other_files_are_read() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("secret.png");
        image::RgbImage::from_pixel(9, 9, image::Rgb([255, 0, 0]))
            .save(&path)
            .unwrap();
        let data = std::fs::read(&path).unwrap();
        let image = |address: &str| {
            let image = format!("<image width='9' height='9' xlink:href='{address}'/>");
            draw(&svg("width='9' height='9'", &image), 9).unwrap()[(4, 4)].0
        };
        let base64 = |data: &[u8]| {
            let digits = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let mut text = String::new();
            for part in data.chunks(3) {
                let mut bytes = [0; 4];
                bytes[1..=part.len()].copy_from_slice(part);
                let number = u32::from_be_bytes(bytes);
                for index in 0..=part.len() {
                    text.push(digits[(number >> (18 - 6 * index) & 63) as usize].into());
                }
            }
            text + ["", "==", "="][data.len() % 3]
        };
        let inside = format!("data:image/png;base64,{}", base64(&data));
        assert_eq!(image(&inside), [255, 0, 0, 255]);
        let path = path.to_str().unwrap();
        for address in [path, &format!("file://{path}"), "secret.png"] {
            assert_eq!(image(address)[3], 0, "{address}");
        }
        // This one claims to be larger than the memory.
        let huge = crate::picture::tests::bitmap_header(60_000, 60_000);
        assert_eq!(
            image(&format!("data:image/png;base64,{}", base64(&huge)))[3],
            0
        );
        // Nor what a definition at the beginning of the file refers to.
        let data = format!("<!DOCTYPE svg [<!ENTITY a SYSTEM 'file://{path}'>]>");
        let data = [
            data.as_bytes(),
            &svg("width='9' height='9'", "<text>&a;</text>"),
        ]
        .concat();
        assert!(draw(&data, 9).is_err());
    }

    #[test]
    fn drawings_that_take_too_long_are_refused() {
        let size = "width='1000' height='1000'";
        let all = "<rect width='1000' height='1000'/>";
        // Ten times as many shapes with every step.
        let mut doubled = format!("<defs><g id='a0'>{all}</g>");
        for step in 1..9 {
            let part = format!("<use xlink:href='#a{}'/>", step - 1).repeat(10);
            write!(doubled, "<g id='a{step}'>{part}</g>").unwrap();
        }
        doubled += "</defs><use xlink:href='#a8'/>";
        let mut patterns = String::from("<defs>");
        for step in 1..30 {
            let part = format!("<rect width='9' height='9' fill='url(#p{})'/>", step - 1);
            let part = part.repeat(10);
            write!(
                patterns,
                "<pattern id='p{step}' width='9' height='9' patternUnits='userSpaceOnUse'>{part}\
                 </pattern>"
            )
            .unwrap();
        }
        patterns += "</defs><rect width='1000' height='1000' fill='url(#p29)'/>";
        let group = "<g fill='url(#p";
        let groups = patterns.replace("<rect width='9' height='9' fill='url(#p", group);
        let shapes = "<path d='M0 0h9v9z'/>".repeat(10);
        let groups = groups.replace(")'/></pattern>", &format!(")'>{shapes}</g></pattern>"));
        let groups = groups.replace(")'/>", ")'/></g>");
        let rules = patterns.replace("fill='url(#p", "class='c");
        let rules = rules.replace(")'/>", "'/>");
        let style: String = (0..30)
            .map(|step| format!("rect.c{step}, .none {{ fill: url(\"#p{step}\") }}"))
            .collect();
        let rules = format!("<style>{style}</style>{rules}");
        let mut markers = String::from("<marker id='m0'><path d='M0 0h9v9'/></marker>");
        for step in 1..6 {
            let line = "h1v1".repeat(200);
            let line = format!(
                "<path d='M0 0{line}' style='marker-mid:url(#m{})'/>",
                step - 1
            );
            write!(
                markers,
                "<marker id='m{step}' overflow='visible'>{line}</marker>"
            )
            .unwrap();
        }
        markers += "<path d='M0 0h1v1h1' marker-mid='url(#m5)'/>";
        let layers = |count: usize, content: &str| {
            let (open, close) = ("<g opacity='.9'>".repeat(count), "</g>".repeat(count));
            format!("{open}{content}{close}")
        };
        let tile = "<pattern id='t' width='1e6' height='1e6' patternUnits='userSpaceOnUse'>\
                    <path d='M0 0h9v9z'/></pattern><rect width='9' height='9' fill='url(#t)'/>";
        let kernel = "1 ".repeat(10_000);
        let filter = format!(
            "<filter id='f'><feConvolveMatrix order='100' kernelMatrix='{kernel}'/></filter>\
             <g filter='url(#f)'>{all}</g>"
        );
        let entities = "<!DOCTYPE svg [<!ENTITY a 'aaaaaaaaaa'>\
            <!ENTITY b '&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;'><!ENTITY c '&b;&b;&b;&b;&b;&b;&b;&b;&b;'>\
            <!ENTITY d '&c;&c;&c;&c;&c;&c;&c;&c;&c;'><!ENTITY e '&d;&d;&d;&d;&d;&d;&d;&d;&d;'>\
            <!ENTITY f '&e;&e;&e;&e;&e;&e;&e;&e;&e;'><!ENTITY g '&f;&f;&f;&f;&f;&f;&f;&f;&f;'>]>";
        let entities = [entities.as_bytes(), &svg(size, "<text>&g;&g;&g;&g;</text>")].concat();
        let evil = [
            ("many copies", svg(size, &doubled)),
            ("patterns in patterns", svg(size, &patterns)),
            ("patterns of groups", svg(size, &groups)),
            ("rules", svg(size, &rules)),
            ("markers", svg(size, &markers)),
            (
                "many layers",
                svg(size, &layers(DEPTH as usize - 5, &all.repeat(50))),
            ),
            ("deep", svg(size, &layers(100_000, all))),
            ("a large tile", svg(size, tile)),
            ("a slow filter", svg(size, &filter)),
            ("entities", entities),
            ("many bytes", vec![b' '; TEXT as usize + 1]),
        ];
        for (name, data) in evil {
            let start = Instant::now();
            let drawing = Drawing::read(&data);
            let is_drawn = drawing.is_ok_and(|drawing| drawing.draw(8192, 1 << 28).is_ok());
            assert!(!is_drawn, "{name}");
            assert!(start.elapsed().as_secs() < 20, "{name}");
        }
        // As deep as it can be, on a thread with the usual stack.
        let deep = svg(size, &layers(DEPTH as usize - 5, all));
        let thread = std::thread::spawn(move || draw(&deep, 100).is_ok());
        assert!(thread.join().unwrap());
    }

    #[test]
    fn text_is_drawn() {
        let mut fonts = Database::new();
        fonts.load_system_fonts();
        if fonts.is_empty() {
            return;
        }
        let text = "<text y='15' font-family='No such font' font-size='20'>MMMM</text>";
        let pixels = draw(&svg("width='40' height='20'", text), 40).unwrap();
        assert!(pixels.pixels().any(|pixel| pixel.0[3] > 200));
    }
}
