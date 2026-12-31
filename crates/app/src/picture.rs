//! Reading of picture files.

mod jpeg;
mod png;
pub mod reading;
pub mod room;
mod shrink;
pub mod svg;

use self::{jpeg::Jpeg, png::Png, shrink::fitting, svg::Drawing};
use egui::ColorImage;
use ferro_vfs::Entry;
use image::{
    DynamicImage, ImageDecoder, ImageError, ImageFormat, ImageReader, ImageResult, Limits,
    error::{LimitError, LimitErrorKind},
    metadata::Orientation,
};
use std::io::Cursor;

/// Whether the name says that a file is a picture that can be shown.
pub fn is_picture(entry: &Entry) -> bool {
    let extension = entry.split_name().1.to_ascii_lowercase();
    [
        "png", "jpg", "jpeg", "gif", "bmp", "webp", "ico", "tif", "tiff", "svg", "svgz",
    ]
    .contains(&extension.as_str())
}

/// What a file says about its picture before any pixels are read.
#[derive(Debug, Clone, Copy)]
pub struct Plan {
    /// Not known for drawings.
    pub size: Option<[u32; 2]>,
    /// How much is needed to read it, and to make it smaller.
    pub memory: u64,
    /// How long its longest side is going to be at most.
    pub largest: u32,
}

/// Less than this is not worth it on a screen.
const SMALL: u32 = 1024;

impl Plan {
    /// `data` can be the beginning of a file. Often, but not always, that is enough. The
    /// picture becomes smaller if there is not more than `most` memory for it.
    pub fn of(data: &[u8], largest: u32, most: u64) -> ImageResult<Self> {
        if svg::is_vector(data) {
            // Large ones are drawn later.
            let pixels = u64::from(largest.min(512)).pow(2);
            return Ok(Self {
                size: None,
                memory: svg::memory(data) + 8 * pixels + LITTLE,
                largest,
            });
        }
        let source = Source::of(data, largest, u64::MAX)?;
        let size = source.size();
        let [width, height] = fitting(size, largest).map(u64::from);
        let small = 4 * width * height;
        // Some rows, and tables.
        let tables = 64 * u64::from(size[0]) + LITTLE;
        let memory = source.bytes() + source.work().max(small) + tables;
        // PNG is made smaller while it is read.
        let fixed = tables
            + match source {
                Source::Png(_) => 0,
                _ => source.bytes(),
            };
        if memory > most && small > source.work() && most > fixed {
            let ratio = (most - fixed) as f64 / (memory - fixed) as f64;
            let largest = (width.max(height) as f64 * ratio.sqrt()) as u32;
            if largest >= SMALL {
                return Self::of(data, largest, u64::MAX);
            }
        }
        Ok(Self {
            size: Some(size),
            memory,
            largest,
        })
    }
}

/// What everything needs.
const LITTLE: u64 = 1 << 20;

/// A file whose beginning was read.
enum Source<'a> {
    Jpeg(Box<Jpeg<'a>>),
    Png(Box<Png<'a>>),
    Other(ImageFormat, Box<dyn ImageDecoder + 'a>),
}

impl<'a> Source<'a> {
    fn of(data: &'a [u8], largest: u32, memory: u64) -> ImageResult<Self> {
        if jpeg::is_jpeg(data) {
            let jpeg = Jpeg::read(data, |size| fitting(size, largest))?;
            return Ok(Self::Jpeg(Box::new(jpeg)));
        }
        if let Some(png) = Png::read(data, |size| fitting(size, largest)) {
            return Ok(Self::Png(Box::new(png)));
        }
        let mut reader = ImageReader::new(Cursor::new(data)).with_guessed_format()?;
        let mut limits = Limits::default();
        limits.max_alloc = Some(memory);
        reader.limits(limits);
        let format = reader.format();
        let decoder = reader.into_decoder()?;
        // Without a format there is no decoder.
        let format = format.unwrap_or(ImageFormat::Png);
        Ok(Self::Other(format, Box::new(decoder)))
    }

    fn size(&self) -> [u32; 2] {
        match self {
            Self::Jpeg(jpeg) => jpeg.size,
            Self::Png(png) => png.size,
            Self::Other(_, decoder) => decoder.dimensions().into(),
        }
    }

    /// Bytes for all pixels, as they are after reading.
    fn bytes(&self) -> u64 {
        match self {
            Self::Jpeg(jpeg) => jpeg.bytes(),
            Self::Png(png) => png.bytes(),
            Self::Other(_, decoder) => decoder.total_bytes(),
        }
    }

    /// How much is needed on the way. This is what the libraries of the formats do.
    fn work(&self) -> u64 {
        let [width, height] = self.size().map(u64::from);
        match self {
            Self::Jpeg(jpeg) => jpeg.work,
            Self::Png(_) => 0,
            // Reads each block into memory of its own, which can be the whole picture.
            Self::Other(ImageFormat::Tiff | ImageFormat::Ico, _) => self.bytes(),
            // With all colors, and once more as it is in the file.
            Self::Other(ImageFormat::WebP | ImageFormat::Gif, _) => 5 * width * height,
            Self::Other(..) => 0,
        }
    }

    fn orientation(&mut self) -> Orientation {
        match self {
            Self::Jpeg(jpeg) => jpeg.orientation,
            Self::Png(png) => png.orientation(),
            Self::Other(_, decoder) => decoder.orientation().unwrap_or(Orientation::NoTransforms),
        }
    }

    fn pixels(self) -> ImageResult<DynamicImage> {
        match self {
            Self::Jpeg(jpeg) => jpeg.pixels(),
            Self::Png(png) => png.pixels(),
            Self::Other(_, decoder) => DynamicImage::from_decoder(decoder),
        }
    }
}

pub struct Picture {
    /// Not smaller than needed, but maybe larger, and not turned yet.
    pixels: DynamicImage,
    /// The size to have before it is turned.
    to: [u32; 2],
    /// Cameras note how they were held instead of turning the picture.
    orientation: Orientation,
    /// Before it was made smaller.
    pub size: [u32; 2],
}

impl Picture {
    /// Reads pixels. Fails if that needs more than `memory` bytes, as files can claim any
    /// size.
    fn read(data: &[u8], largest: u32, memory: u64) -> ImageResult<Self> {
        let mut source = Source::of(data, largest, memory)?;
        // The limit above is only for what some decoders need on the way.
        if source.bytes() > memory {
            let kind = LimitErrorKind::InsufficientMemory;
            return Err(ImageError::Limits(LimitError::from_kind(kind)));
        }
        let (size, orientation) = (source.size(), source.orientation());
        let pixels = source.pixels()?;
        let to = fitting(size, largest);
        Ok(Self {
            pixels,
            to,
            orientation,
            size: match shrink::is_on_its_side(orientation) {
                true => [size[1], size[0]],
                false => size,
            },
        })
    }

    fn drawn(drawing: &Drawing, largest: u32, memory: u64) -> ImageResult<Self> {
        let pixels = DynamicImage::from(drawing.draw(largest, memory)?);
        Ok(Self {
            to: [pixels.width(), pixels.height()],
            pixels,
            orientation: Orientation::NoTransforms,
            size: drawing.size().map(|side| side.round() as u32),
        })
    }

    /// For the screen.
    pub fn colors(&self) -> ColorImage {
        shrink::colors(&self.pixels, self.to, self.orientation)
    }

    pub fn image(&self) -> DynamicImage {
        shrink::image(&self.pixels, self.to, self.orientation)
    }
}

/// Reads a small picture that is in memory, whose longest side is `largest` at most.
/// Drawings, which have no pixels, fill the space.
pub fn decode(data: &[u8], largest: u32, memory: u64) -> ImageResult<Picture> {
    if svg::is_vector(data) {
        return Picture::drawn(&Drawing::read(data)?, largest, memory);
    }
    Picture::read(data, largest, memory)
}

pub fn to_egui(pixels: &DynamicImage) -> ColorImage {
    let size = [pixels.width(), pixels.height()];
    shrink::colors(pixels, size, Orientation::NoTransforms)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use image::{GrayImage, ImageFormat, RgbImage, imageops::FilterType};
    use jpeg_encoder::{Encoder, SamplingFactor};
    use std::{
        alloc::{GlobalAlloc, Layout, System},
        cell::Cell,
    };

    pub fn png(width: u32, height: u32) -> Vec<u8> {
        let mut data = Vec::new();
        let picture = RgbImage::from_pixel(width, height, image::Rgb([200, 40, 40]));
        let target = &mut Cursor::new(&mut data);
        picture.write_to(target, ImageFormat::Png).unwrap();
        data
    }

    /// All its points are read at once, unlike those of PNG.
    pub fn bitmap(width: u32, height: u32) -> Vec<u8> {
        let mut data = Vec::new();
        let picture = RgbImage::from_pixel(width, height, image::Rgb([40, 200, 40]));
        let target = &mut Cursor::new(&mut data);
        picture.write_to(target, ImageFormat::Bmp).unwrap();
        data
    }

    /// The start of a bitmap that claims to have this size.
    pub fn bitmap_header(width: i32, height: i32) -> Vec<u8> {
        let mut data = b"BM".to_vec();
        for number in [
            1000,
            0,
            54,
            40,
            width,
            height,
            1 | 24 << 16,
            0,
            0,
            0,
            0,
            0,
            0,
        ] {
            data.extend(number.to_le_bytes());
        }
        data
    }

    /// Counts the memory of each thread.
    struct Counted;

    thread_local! {
        static NOW: Cell<i64> = const { Cell::new(0) };
        static PEAK: Cell<i64> = const { Cell::new(0) };
    }

    fn count(bytes: i64) {
        let now = NOW.get() + bytes;
        NOW.set(now);
        PEAK.set(PEAK.get().max(now));
    }

    // SAFETY: the system does the work, and counting needs no memory.
    unsafe impl GlobalAlloc for Counted {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            count(layout.size() as i64);
            // SAFETY: promised by the caller, as below.
            unsafe { System.alloc(layout) }
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            count(layout.size() as i64);
            // SAFETY: as above.
            unsafe { System.alloc_zeroed(layout) }
        }

        unsafe fn dealloc(&self, memory: *mut u8, layout: Layout) {
            count(-(layout.size() as i64));
            // SAFETY: as above.
            unsafe { System.dealloc(memory, layout) }
        }

        unsafe fn realloc(&self, memory: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            // It may have to be copied. Then both are there for a moment.
            count(size as i64);
            count(-(layout.size() as i64));
            // SAFETY: as above.
            unsafe { System.realloc(memory, layout, size) }
        }
    }

    #[global_allocator]
    static MEMORY: Counted = Counted;

    /// How much memory this thread needs at most for something.
    pub fn peak<T>(work: impl FnOnce() -> T) -> (T, u64) {
        let before = NOW.get();
        PEAK.set(before);
        let result = work();
        (result, (PEAK.get() - before) as u64)
    }

    pub fn jpeg(picture: &RgbImage, sampling: SamplingFactor, is_progressive: bool) -> Vec<u8> {
        let mut data = Vec::new();
        let mut encoder = Encoder::new(&mut data, 90);
        encoder.set_sampling_factor(sampling);
        encoder.set_progressive(is_progressive);
        let [width, height] = [picture.width(), picture.height()].map(|side| side as u16);
        let colors = jpeg_encoder::ColorType::Rgb;
        encoder.encode(picture, width, height, colors).unwrap();
        data
    }

    /// Soft and hard edges.
    fn scene(width: u32, height: u32) -> RgbImage {
        RgbImage::from_fn(width, height, |x, y| {
            let (left, top) = (x as f32 / width as f32, y as f32 / height as f32);
            let is_in = (left - 0.5).hypot(top - 0.5) < 0.3;
            let blue = if is_in { 220 } else { 30 };
            image::Rgb([(left * 255.0) as u8, (top * 255.0) as u8, blue])
        })
    }

    /// The same picture in all kinds of files.
    fn files(picture: &RgbImage) -> Vec<(&'static str, Vec<u8>)> {
        let colors = DynamicImage::from(picture.clone());
        let file = |picture: &DynamicImage, format: ImageFormat| {
            let mut data = Vec::new();
            picture
                .write_to(&mut Cursor::new(&mut data), format)
                .unwrap();
            data
        };
        let deep = DynamicImage::from(colors.to_rgb16());
        let clear = DynamicImage::from(colors.to_rgba8());
        vec![
            ("png", file(&colors, ImageFormat::Png)),
            ("png with alpha", file(&clear, ImageFormat::Png)),
            ("png with 16 bits", file(&deep, ImageFormat::Png)),
            ("bmp", file(&colors, ImageFormat::Bmp)),
            ("tiff", file(&colors, ImageFormat::Tiff)),
            ("tiff with 16 bits", file(&deep, ImageFormat::Tiff)),
            ("webp", file(&colors, ImageFormat::WebP)),
            ("gif", file(&colors, ImageFormat::Gif)),
            ("jpeg", jpeg(picture, SamplingFactor::F_1_1, false)),
            ("jpeg 4:2:0", jpeg(picture, SamplingFactor::F_2_2, false)),
            (
                "progressive jpeg",
                jpeg(picture, SamplingFactor::F_1_1, true),
            ),
            (
                "progressive jpeg 4:2:0",
                jpeg(picture, SamplingFactor::F_2_2, true),
            ),
        ]
    }

    /// Checks all kinds at the same time.
    fn each_file(picture: &RgbImage, check: impl Fn(&str, &[u8]) + Sync) {
        std::thread::scope(|scope| {
            for (name, data) in files(picture) {
                let check = &check;
                scope.spawn(move || check(name, &data));
            }
        });
    }

    #[test]
    fn it_is_known_before_how_much_a_picture_needs() {
        each_file(&scene(1600, 1200), |name, data| {
            for largest in [128, 700, 2000] {
                let plan = Plan::of(data, largest, u64::MAX).unwrap();
                assert_eq!(plan.size, Some([1600, 1200]));
                let work = || Picture::read(data, largest, 1 << 30).unwrap().colors();
                let (colors, needed) = peak(work);
                let to = fitting([1600, 1200], largest).map(|side| side as usize);
                assert_eq!(colors.size, to);
                // Not much more than necessary, or others wait for nothing.
                let is_good = needed <= plan.memory && plan.memory <= 2 * needed + (3 << 20);
                assert!(is_good, "{name}, {largest}: {needed}, not {}", plan.memory);
            }
        });
    }

    #[test]
    fn pictures_become_smaller_if_there_is_little_memory() {
        let data = bitmap(3000, 2000);
        let all = Plan::of(&data, 8192, u64::MAX).unwrap();
        assert_eq!((all.largest, all.memory), (8192, 42_192_000 + LITTLE));
        let less = Plan::of(&data, 8192, 30_000_000).unwrap();
        assert!((29_000_000..=30_000_000).contains(&less.memory), "{less:?}");
        assert!((1900..2200).contains(&less.largest), "{less:?}");
        // This would not be worth it.
        for most in [19_300_000, 10_000_000] {
            assert_eq!(Plan::of(&data, 8192, most).unwrap().largest, 8192);
        }
        let less = Plan::of(&png(6000, 5000), 5000, 100_000_000).unwrap();
        assert!(
            (98_000_000..=100_000_000).contains(&less.memory),
            "{less:?}"
        );
    }

    #[test]
    fn it_is_known_before_how_much_a_drawing_needs() {
        let part = |x: u32| {
            let (y, end) = (x * 7 % 500, x % 13);
            format!(r#"<path d="M{x} {y}l5.5 {end}h3v4z" fill="red"/>"#)
        };
        let circle = |x: u32| format!(r#"<circle cx="{x}" cy="9" r="3"/>"#);
        let points = |x: u32| format!("{x} {},", x * 7 % 500);
        let shapes: [String; 3] = [
            (0..20_000).map(part).collect(),
            (0..20_000).map(circle).collect(),
            format!(
                r#"<polyline points="{}"/>"#,
                (0..200_000).map(points).collect::<String>()
            ),
        ];
        for shapes in shapes {
            let data = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="500" height="500">{shapes}</svg>"#
            );
            let plan = Plan::of(data.as_bytes(), 256, u64::MAX).unwrap();
            let (picture, needed) = peak(|| decode(data.as_bytes(), 256, 1 << 30).unwrap());
            assert_eq!(picture.size, [500, 500]);
            let ratio = needed as f64 / data.len() as f64;
            assert!(
                needed <= plan.memory,
                "{needed}, not {}: {ratio}",
                plan.memory
            );
        }
    }

    #[test]
    fn small_pictures_of_all_kinds_look_like_large_ones() {
        let scene = scene(1500, 1100);
        each_file(&scene, |name, data| {
            for largest in [128, 500, 1000] {
                let small = decode(data, largest, 1 << 30).unwrap();
                assert_eq!(small.size, [1500, 1100]);
                let small = small.image().to_rgb8();
                let large = DynamicImage::from(scene.clone());
                let large = large
                    .resize(largest, largest, FilterType::Triangle)
                    .to_rgb8();
                assert_eq!(small.dimensions(), large.dimensions());
                let count = small.as_raw().len() as f64;
                let both = small.as_raw().iter().zip(large.as_raw());
                let sum: u32 = both.map(|(a, b)| u32::from(a.abs_diff(*b))).sum();
                let average = f64::from(sum) / count;
                // Files with 256 colors have others.
                let most = if name == "gif" { 8.0 } else { 2.5 };
                assert!(average < most, "{name}, {largest}: {average}");
            }
        });
    }

    #[test]
    fn small_pictures_of_large_photos_need_little() {
        let photo = jpeg(&scene(4000, 3000), SamplingFactor::F_2_2, false);
        let (picture, needed) = peak(|| Picture::read(&photo, 256, 1 << 30).unwrap());
        assert_eq!(picture.size, [4000, 3000]);
        // All pixels would be 36 MB.
        assert!(needed < 3 << 20, "{needed}");
        let map = png(4000, 3000);
        let (_, needed) = peak(|| Picture::read(&map, 256, 1 << 30).unwrap());
        assert!(needed < 1 << 20, "{needed}");
        let gray = GrayImage::from_fn(900, 700, |x, _| image::Luma([(x / 4) as u8]));
        let mut data = Vec::new();
        gray.write_to(&mut Cursor::new(&mut data), ImageFormat::Jpeg)
            .unwrap();
        let picture = decode(&data, 200, 1 << 30).unwrap();
        assert_eq!(picture.pixels.color(), image::ColorType::L8);
        let small = picture.image().to_luma8();
        assert_eq!(small.dimensions(), (200, 156));
        assert!(small.get_pixel(100, 80).0[0].abs_diff(112) < 4);
    }

    #[test]
    fn pictures_become_smaller_but_not_larger() {
        for (from, to) in [
            ((1000, 500), [100, 50]),
            ((150, 300), [50, 100]),
            ((30, 20), [30, 20]),
        ] {
            let picture = decode(&png(from.0, from.1), 100, 1 << 30).unwrap();
            assert_eq!(picture.size, [from.0, from.1]);
            let image = picture.colors();
            assert_eq!(image.size, to);
            let color = image.pixels[to[0] * to[1] / 2];
            assert_eq!(color, egui::Color32::from_rgb(200, 40, 40));
        }
    }

    #[test]
    fn huge_and_broken_pictures_are_refused() {
        // 11 GB
        let error = decode(&bitmap_header(60_000, 60_000), 100, 1 << 30).err();
        assert!(matches!(error, Some(ImageError::Limits(_))), "{error:?}");
        assert!(decode(&bitmap(1000, 1000), 100, 1 << 20).is_err());
        assert!(decode(&png(1000, 1000), 100, 1 << 24).is_ok());
        for data in [&b""[..], b"no picture", &png(300, 300)[..60]] {
            assert!(decode(data, 100, 1 << 30).is_err());
        }
    }
}
