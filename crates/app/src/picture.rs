//! Reading of picture files.

pub mod svg;

use self::svg::Drawing;
use egui::ColorImage;
use ferro_vfs::Entry;
use image::{
    DynamicImage, ImageDecoder, ImageError, ImageReader, ImageResult, Limits,
    error::{LimitError, LimitErrorKind},
    imageops::FilterType,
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

pub struct Picture {
    pub pixels: DynamicImage,
    /// Before it was made smaller.
    pub size: [u32; 2],
}

/// Reads a picture and makes it smaller if a side is longer than `largest`.
/// Fails if that needs more than `memory` bytes, as files can claim any size. Drawings,
/// which have no pixels, fill the space.
pub fn decode(data: &[u8], largest: u32, memory: u64) -> ImageResult<Picture> {
    if svg::is_vector(data) {
        let drawing = Drawing::read(data)?;
        return Ok(Picture {
            pixels: drawing.draw(largest, memory)?.into(),
            size: drawing.size().map(|side| side.round() as u32),
        });
    }
    let mut reader = ImageReader::new(Cursor::new(data)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(memory);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    // The limit above is only for what decoders need on the way.
    if decoder.total_bytes() > memory {
        let kind = LimitErrorKind::InsufficientMemory;
        return Err(ImageError::Limits(LimitError::from_kind(kind)));
    }
    // Cameras note how they were held instead of turning the picture.
    let orientation = decoder.orientation();
    let mut pixels = DynamicImage::from_decoder(decoder)?;
    if let Ok(orientation) = orientation {
        pixels.apply_orientation(orientation);
    }
    let size = [pixels.width(), pixels.height()];
    // The first way is fast, the second one looks good.
    let near = largest.saturating_mul(2);
    if size[0].max(size[1]) > near.saturating_mul(2) {
        pixels = pixels.thumbnail(near, near);
    }
    if size[0].max(size[1]) > largest {
        pixels = pixels.resize(largest, largest, FilterType::Triangle);
    }
    Ok(Picture { pixels, size })
}

pub fn to_egui(pixels: &DynamicImage) -> ColorImage {
    let pixels = pixels.to_rgba8();
    let size = [pixels.width() as usize, pixels.height() as usize];
    ColorImage::from_rgba_unmultiplied(size, pixels.as_raw())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use image::{ImageFormat, RgbImage};

    pub fn png(width: u32, height: u32) -> Vec<u8> {
        let mut data = Vec::new();
        let picture = RgbImage::from_pixel(width, height, image::Rgb([200, 40, 40]));
        let target = &mut Cursor::new(&mut data);
        picture.write_to(target, ImageFormat::Png).unwrap();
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

    #[test]
    fn pictures_become_smaller_but_not_larger() {
        for (from, to) in [
            ((1000, 500), [100, 50]),
            ((150, 300), [50, 100]),
            ((30, 20), [30, 20]),
        ] {
            let picture = decode(&png(from.0, from.1), 100, 1 << 30).unwrap();
            assert_eq!(picture.size, [from.0, from.1]);
            let image = to_egui(&picture.pixels);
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
        assert!(decode(&png(1000, 1000), 100, 1 << 20).is_err());
        assert!(decode(&png(1000, 1000), 100, 1 << 24).is_ok());
        for data in [&b""[..], b"no picture", &png(300, 300)[..60]] {
            assert!(decode(data, 100, 1 << 30).is_err());
        }
    }
}
