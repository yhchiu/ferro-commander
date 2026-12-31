//! PNG, whose rows can be made smaller one after the other. So there never are all pixels of
//! the file in memory.

use super::shrink::{Rows, small};
use image::{
    DynamicImage, ImageError, ImageFormat, ImageResult, error::DecodingError, metadata::Orientation,
};
use png::{BitDepth, ColorType, Decoder, Reader, Transformations};
use std::io::Cursor;

fn broken(error: impl std::error::Error + Send + Sync + 'static) -> ImageError {
    ImageError::Decoding(DecodingError::new(ImageFormat::Png.into(), error))
}

/// A file whose beginning was read.
pub struct Png<'a> {
    reader: Reader<Cursor<&'a [u8]>>,
    /// Bytes for each pixel.
    parts: usize,
    pub size: [u32; 2],
    /// The size in which the picture is needed.
    to: [u32; 2],
}

impl<'a> Png<'a> {
    /// `fit` tells which size the picture is needed in. None if it cannot be read like this.
    pub fn read(data: &'a [u8], fit: impl Fn([u32; 2]) -> [u32; 2]) -> Option<Self> {
        let mut decoder = Decoder::new(Cursor::new(data));
        decoder.set_transformations(Transformations::EXPAND | Transformations::STRIP_16);
        let reader = decoder.read_info().ok()?;
        let parts = match reader.output_color_type() {
            (ColorType::Grayscale, BitDepth::Eight) => 1,
            (ColorType::GrayscaleAlpha, BitDepth::Eight) => 2,
            (ColorType::Rgb, BitDepth::Eight) => 3,
            (ColorType::Rgba, BitDepth::Eight) => 4,
            _ => return None,
        };
        let size: [u32; 2] = reader.info().size().into();
        let to = fit(size);
        // Interlaced ones begin with a few points of all rows.
        (!reader.info().interlaced && to != size).then_some(Self {
            reader,
            parts,
            size,
            to,
        })
    }

    /// Bytes for all pixels of the smaller picture.
    pub fn bytes(&self) -> u64 {
        let [width, height] = self.to.map(u64::from);
        width * height * if self.has_alpha() { 4 } else { 3 }
    }

    pub fn orientation(&self) -> Orientation {
        let exif = self.reader.info().exif_metadata.as_ref();
        exif.and_then(|exif| Orientation::from_exif_chunk(exif))
            .unwrap_or(Orientation::NoTransforms)
    }

    /// In the size that is needed.
    pub fn pixels(self) -> ImageResult<DynamicImage> {
        let to = self.to;
        small(self, to)
    }
}

impl Rows for Png<'_> {
    type Error = ImageError;

    fn size(&self) -> [u32; 2] {
        self.size
    }

    fn has_alpha(&self) -> bool {
        matches!(self.parts, 2 | 4)
    }

    fn row(&mut self, _: u32, mut put: impl FnMut(u32, [u8; 4])) -> ImageResult<()> {
        let row = self.reader.next_row().map_err(broken)?;
        let Some(row) = row else {
            return Err(broken(std::io::Error::from(
                std::io::ErrorKind::UnexpectedEof,
            )));
        };
        let pixels = row.data().chunks_exact(self.parts).zip(0..self.size[0]);
        match self.parts {
            1 => pixels.for_each(|(p, x)| put(x, [p[0], p[0], p[0], 255])),
            2 => pixels.for_each(|(p, x)| put(x, [p[0], p[0], p[0], p[1]])),
            3 => pixels.for_each(|(p, x)| put(x, [p[0], p[1], p[2], 255])),
            _ => pixels.for_each(|(p, x)| put(x, [p[0], p[1], p[2], p[3]])),
        }
        Ok(())
    }
}
