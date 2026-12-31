//! JPEG, which can be read in a half, a quarter or an eighth of its size.
//! That is faster and needs much less memory than to make it smaller afterwards.

use image::{
    DynamicImage, GrayAlphaImage, GrayImage, ImageError, ImageFormat, ImageResult, RgbImage,
    RgbaImage,
    error::{DecodingError, LimitError, LimitErrorKind},
    metadata::Orientation,
};
use zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
use zune_jpeg::{JpegDecoder, JpegScale, errors::DecodeErrors};

/// From small to large. The decoder has more, but those need more memory than the full size.
const SCALES: [JpegScale; 4] = [
    JpegScale::Eighth,
    JpegScale::Quarter,
    JpegScale::ThreeEighths,
    JpegScale::Half,
];

pub fn is_jpeg(data: &[u8]) -> bool {
    data.starts_with(&[0xff, 0xd8, 0xff])
}

fn broken(error: DecodeErrors) -> ImageError {
    // Other kinds of errors do not implement what the library needs.
    ImageError::Decoding(DecodingError::new(
        ImageFormat::Jpeg.into(),
        error.to_string(),
    ))
}

/// A file whose beginning was read.
pub struct Jpeg<'a> {
    decoder: JpegDecoder<ZCursor<&'a [u8]>>,
    pub size: [u32; 2],
    pub orientation: Orientation,
    scale: Option<JpegScale>,
    colors: ColorSpace,
    /// How much it needs on the way.
    pub work: u64,
}

impl<'a> Jpeg<'a> {
    /// `fit` tells which size the picture is needed in.
    pub fn read(data: &'a [u8], fit: impl Fn([u32; 2]) -> [u32; 2]) -> ImageResult<Self> {
        let options = DecoderOptions::default()
            .set_strict_mode(false)
            .set_max_width(usize::MAX)
            .set_max_height(usize::MAX);
        let mut decoder = JpegDecoder::new_with_options(ZCursor::new(data), options);
        decoder.decode_headers().map_err(broken)?;
        let missing = || broken(DecodeErrors::FormatStatic("no size"));
        let (width, height) = decoder.dimensions().ok_or_else(missing)?;
        let colors = match decoder.input_colorspace() {
            Some(
                colors
                @ (ColorSpace::RGB | ColorSpace::RGBA | ColorSpace::Luma | ColorSpace::LumaA),
            ) => colors,
            _ => ColorSpace::RGB,
        };
        decoder.set_options(options.jpeg_set_out_colorspace(colors));
        let size = [width, height].map(|side| side as u32);
        let to = fit(size).map(|side| side as usize);
        let fits = |&scale: &JpegScale| {
            let scaled = decoder.scaled_dimensions(scale);
            scaled.is_some_and(|(width, height)| width >= to[0] && height >= to[1])
        };
        let scale = SCALES.into_iter().find(fits);

        let layout = decoder.raw_output().layout().unwrap_or_default();
        let planes: u64 = layout.iter().map(|plane| plane.byte_size as u64).sum();
        let info = decoder.info();
        let is_split =
            info.is_none_or(|info| info.sof.is_progressive() || has_scans(data, info.components));
        // Two bytes for each number until all scans are read.
        let numbers = if is_split { 2 * planes } else { 0 };
        // As it is before it gets its colors: two bytes for each part of each pixel, and
        // complete blocks at the edges.
        let parts = layout.iter().filter(|plane| plane.byte_size > 0).count() as u64;
        let scaled = scale.and_then(|scale| decoder.scaled_dimensions(scale));
        let scaled = scaled.map_or(0, |(width, height)| {
            2 * parts * (width as u64 + 32) * (height as u64 + 32)
        });
        let orientation = decoder
            .exif()
            .and_then(|exif| Orientation::from_exif_chunk(exif))
            .unwrap_or(Orientation::NoTransforms);
        Ok(Self {
            work: numbers + scaled + 128 * u64::from(size[0]),
            decoder,
            size,
            orientation,
            scale,
            colors,
        })
    }

    /// The size in which it is going to be read.
    fn read_size(&self) -> [usize; 2] {
        let scaled = self
            .scale
            .and_then(|scale| self.decoder.scaled_dimensions(scale));
        scaled.map_or(self.size.map(|side| side as usize), Into::into)
    }

    /// Bytes for all pixels.
    pub fn bytes(&self) -> u64 {
        let [width, height] = self.read_size();
        width as u64 * height as u64 * self.colors.num_components() as u64
    }

    pub fn pixels(mut self) -> ImageResult<DynamicImage> {
        let [width, height] = self.read_size().map(|side| side as u32);
        let none =
            |_| ImageError::Limits(LimitError::from_kind(LimitErrorKind::InsufficientMemory));
        let bytes = usize::try_from(self.bytes()).unwrap_or(usize::MAX);
        let mut data = Vec::new();
        data.try_reserve_exact(bytes).map_err(none)?;
        data.resize(bytes, 0);
        let result = match self.scale {
            Some(scale) => self.decoder.decode_scaled_into(scale, &mut data),
            None => self.decoder.decode_into(&mut data),
        };
        result.map_err(broken)?;
        let image = match self.colors {
            ColorSpace::Luma => GrayImage::from_raw(width, height, data).map(Into::into),
            ColorSpace::LumaA => GrayAlphaImage::from_raw(width, height, data).map(Into::into),
            ColorSpace::RGBA => RgbaImage::from_raw(width, height, data).map(Into::into),
            _ => RgbImage::from_raw(width, height, data).map(Into::into),
        };
        image.ok_or_else(|| broken(DecodeErrors::FormatStatic("wrong size")))
    }
}

/// Whether the first scan has not all components, so that there are more scans.
fn has_scans(data: &[u8], components: u8) -> bool {
    let mut rest = &data[2..];
    while let [0xff, marker, high, low, following @ ..] = rest {
        if *marker == 0xda {
            return following.first().is_some_and(|&count| count < components);
        }
        let length = usize::from(u16::from_be_bytes([*high, *low]));
        rest = match marker {
            // Bytes to fill up.
            0xff => &rest[1..],
            _ => rest.get(2 + length..).unwrap_or_default(),
        };
    }
    false
}
