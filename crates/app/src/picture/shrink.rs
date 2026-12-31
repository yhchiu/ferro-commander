//! Makes pictures smaller, or only turns them.

use egui::{Color32, ColorImage};
use image::{DynamicImage, GenericImageView, RgbImage, RgbaImage, metadata::Orientation};
use std::convert::Infallible;

/// The size of a picture after it is made smaller, if a side is longer than `largest`.
pub fn fitting([width, height]: [u32; 2], largest: u32) -> [u32; 2] {
    let ratio = f64::from(largest) / f64::from(width.max(height)).max(1.0);
    if ratio >= 1.0 {
        return [width, height];
    }
    [width, height].map(|side| ((f64::from(side) * ratio).round() as u32).max(1))
}

/// Whether an orientation exchanges width and height.
pub fn is_on_its_side(orientation: Orientation) -> bool {
    matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    )
}

/// Where the pixel of a picture is after it was turned. `size` is the one before.
fn turned(orientation: Orientation, [width, height]: [u32; 2], x: u32, y: u32) -> (u32, u32) {
    let (right, below) = (width - 1 - x, height - 1 - y);
    match orientation {
        Orientation::NoTransforms => (x, y),
        Orientation::Rotate90 => (below, x),
        Orientation::Rotate180 => (right, below),
        Orientation::Rotate270 => (y, right),
        Orientation::FlipHorizontal => (right, y),
        Orientation::FlipVertical => (x, below),
        Orientation::Rotate90FlipH => (y, x),
        Orientation::Rotate270FlipH => (below, right),
    }
}

/// One side of a picture that is made smaller: which part of a new pixel an old one is.
struct Side {
    /// So many old pixels are one new one.
    ratio: f64,
    count: u32,
}

impl Side {
    fn new(from: u32, to: u32) -> Self {
        Self {
            ratio: f64::from(from) / f64::from(to),
            count: to,
        }
    }

    /// The new pixel that an old one belongs to, how much of it that is, and how much the old
    /// one is of the next new pixel.
    fn parts(&self, old: u32) -> (u32, f32, f32) {
        let (start, end) = (f64::from(old) / self.ratio, f64::from(old + 1) / self.ratio);
        let new = (start as u32).min(self.count - 1);
        let limit = f64::from(new + 1);
        if end <= limit || new + 1 == self.count {
            return (new, (end - start) as f32, 0.0);
        }
        (new, (limit - start) as f32, (end - limit) as f32)
    }
}

/// Pixels that come row by row, from above.
pub trait Rows {
    type Error;

    fn size(&self) -> [u32; 2];

    fn has_alpha(&self) -> bool;

    /// Goes through the pixels of the next row, which is the one with this number.
    fn row(&mut self, y: u32, put: impl FnMut(u32, [u8; 4])) -> Result<(), Self::Error>;
}

/// Goes through the pixels of a picture in its new size, which cannot be larger. Each one is
/// the average of what was there. Needs memory for one row only.
fn each<R: Rows>(
    mut rows: R,
    to: [u32; 2],
    mut put: impl FnMut(u32, u32, [u8; 4]),
) -> Result<(), R::Error> {
    let size = rows.size();
    if size.contains(&0) {
        return Ok(());
    }
    if size == to {
        return (0..size[1]).try_for_each(|y| rows.row(y, |x, pixel| put(x, y, pixel)));
    }
    let sides = [Side::new(size[0], to[0]), Side::new(size[1], to[1])];
    let columns: Vec<_> = (0..size[0]).map(|x| sides[0].parts(x)).collect();
    // Colors count as much as they are visible.
    let mut sums = vec![[0_f32; 4]; to[0] as usize];
    let mut line = sums.clone();
    let mut finish = |sums: &mut [[f32; 4]], y: u32| {
        for (x, sum) in sums.iter_mut().enumerate() {
            let [red, green, blue, alpha] = std::mem::take(sum);
            let color = |sum: f32| match alpha > 0.0 {
                true => (255.0 * sum / alpha).round() as u8,
                false => 0,
            };
            let pixel = [color(red), color(green), color(blue), alpha.round() as u8];
            put(x as u32, y, pixel);
        }
    };
    for y in 0..size[1] {
        line.fill([0.0; 4]);
        rows.row(y, |x, [red, green, blue, alpha]| {
            let (column, here, next) = columns[x as usize];
            let values = [red, green, blue, 255].map(f32::from);
            let alpha = f32::from(alpha) * (1.0 / 255.0);
            let mut add = |column: usize, share: f32| {
                let (sum, share) = (&mut line[column], share * alpha);
                (0..4).for_each(|part| sum[part] += values[part] * share);
            };
            add(column as usize, here);
            if next > 0.0 {
                add(column as usize + 1, next);
            }
        })?;
        let (new, here, next) = sides[1].parts(y);
        add(&mut sums, &line, here);
        if next > 0.0 {
            finish(&mut sums, new);
            add(&mut sums, &line, next);
        } else if y + 1 == size[1] || sides[1].parts(y + 1).0 != new {
            finish(&mut sums, new);
        }
    }
    Ok(())
}

fn add(sums: &mut [[f32; 4]], line: &[[f32; 4]], share: f32) {
    for (sum, line) in sums.iter_mut().zip(line) {
        for (sum, value) in sum.iter_mut().zip(line) {
            *sum += value * share;
        }
    }
}

impl Rows for &DynamicImage {
    type Error = Infallible;

    fn size(&self) -> [u32; 2] {
        [self.width(), self.height()]
    }

    fn has_alpha(&self) -> bool {
        self.color().has_alpha()
    }

    fn row(&mut self, y: u32, mut put: impl FnMut(u32, [u8; 4])) -> Result<(), Infallible> {
        let pixels = *self;
        let width = pixels.width() as usize;
        let part = |size: usize| y as usize * width * size..(y as usize + 1) * width * size;
        match pixels {
            DynamicImage::ImageRgb8(image) => {
                let row = image.as_raw()[part(3)].chunks_exact(3);
                row.zip(0..)
                    .for_each(|(pixel, x)| put(x, [pixel[0], pixel[1], pixel[2], 255]));
            }
            DynamicImage::ImageRgba8(image) => {
                let row = image.as_raw()[part(4)].chunks_exact(4);
                row.zip(0..)
                    .for_each(|(pixel, x)| put(x, [pixel[0], pixel[1], pixel[2], pixel[3]]));
            }
            DynamicImage::ImageLuma8(image) => {
                let row = image.as_raw()[part(1)].iter();
                row.zip(0..)
                    .for_each(|(&gray, x)| put(x, [gray, gray, gray, 255]));
            }
            _ => (0..pixels.width()).for_each(|x| put(x, pixels.get_pixel(x, y).0)),
        }
        Ok(())
    }
}

/// For the screen. `to` is the size before it is turned.
pub fn colors(pixels: &DynamicImage, to: [u32; 2], orientation: Orientation) -> ColorImage {
    let size = match is_on_its_side(orientation) {
        true => [to[1], to[0]],
        false => to,
    };
    let mut colors = ColorImage::filled(size.map(|side| side as usize), Color32::TRANSPARENT);
    let Ok(()) = each(pixels, to, |x, y, [red, green, blue, alpha]| {
        let (x, y) = turned(orientation, to, x, y);
        let index = y as usize * size[0] as usize + x as usize;
        colors.pixels[index] = Color32::from_rgba_unmultiplied(red, green, blue, alpha);
    });
    colors
}

/// A smaller picture, which is not turned.
pub fn small<R: Rows>(rows: R, to: [u32; 2]) -> Result<DynamicImage, R::Error> {
    if rows.has_alpha() {
        let mut image = RgbaImage::new(to[0], to[1]);
        each(rows, to, |x, y, pixel| {
            image.put_pixel(x, y, image::Rgba(pixel));
        })?;
        return Ok(image.into());
    }
    let mut image = RgbImage::new(to[0], to[1]);
    each(rows, to, |x, y, [red, green, blue, _]| {
        image.put_pixel(x, y, image::Rgb([red, green, blue]));
    })?;
    Ok(image.into())
}

/// The same as `colors`, but as a picture of the library.
pub fn image(pixels: &DynamicImage, to: [u32; 2], orientation: Orientation) -> DynamicImage {
    let Ok(mut image) = small(pixels, to);
    image.apply_orientation(orientation);
    image
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{LumaA, Rgb, Rgba, imageops::FilterType};

    const ALL: [Orientation; 8] = [
        Orientation::NoTransforms,
        Orientation::Rotate90,
        Orientation::Rotate180,
        Orientation::Rotate270,
        Orientation::FlipHorizontal,
        Orientation::FlipVertical,
        Orientation::Rotate90FlipH,
        Orientation::Rotate270FlipH,
    ];

    /// Soft and hard edges.
    fn scene(width: u32, height: u32) -> RgbaImage {
        RgbaImage::from_fn(width, height, |x, y| {
            let (left, top) = (x as f32 / width as f32, y as f32 / height as f32);
            let is_in = (left - 0.5).hypot(top - 0.5) < 0.3;
            let blue = if is_in { 220 } else { 30 };
            let alpha = if top > 0.8 { 90 } else { 255 };
            Rgba([(left * 255.0) as u8, (top * 255.0) as u8, blue, alpha])
        })
    }

    #[test]
    fn pictures_look_like_those_of_the_library() {
        let scene = DynamicImage::from(scene(731, 497));
        let kinds = [
            scene.clone(),
            scene.to_rgb8().into(),
            scene.to_luma8().into(),
            scene.to_luma_alpha8().into(),
            scene.to_rgb16().into(),
            scene.to_rgba32f().into(),
        ];
        for kind in kinds {
            for largest in [730, 300, 97, 20] {
                let to = fitting([731, 497], largest);
                let ours = image(&kind, to, Orientation::NoTransforms).to_rgba8();
                let theirs = kind
                    .resize(largest, largest, FilterType::Triangle)
                    .to_rgba8();
                assert_eq!(ours.dimensions(), theirs.dimensions());
                let count = ours.as_raw().len();
                let both = ours.as_raw().iter().zip(theirs.as_raw());
                let sum: u32 = both.map(|(a, b)| u32::from(a.abs_diff(*b))).sum();
                let average = f64::from(sum) / count as f64;
                assert!(average < 2.0, "{:?}, {largest}: {average}", kind.color());
            }
        }
    }

    #[test]
    fn pictures_are_turned() {
        let scene = DynamicImage::from(scene(60, 40));
        for orientation in ALL {
            let mut expected = scene.clone();
            expected.apply_orientation(orientation);
            let expected = expected.to_rgba8();
            assert_eq!(image(&scene, [60, 40], orientation).to_rgba8(), expected);
            let colors = colors(&scene, [60, 40], orientation);
            let size = [expected.width() as usize, expected.height() as usize];
            let expected = ColorImage::from_rgba_unmultiplied(size, expected.as_raw());
            assert_eq!(colors.size, expected.size);
            assert!(colors.pixels == expected.pixels, "{orientation:?}");
        }
    }

    #[test]
    fn nothing_is_lost_at_the_edges() {
        for (from, to) in [(7, 3), (100, 99), (3, 1), (1000, 7), (5, 5)] {
            let side = Side::new(from, to);
            let mut sums = vec![0.0; to as usize + 1];
            for old in 0..from {
                let (new, here, next) = side.parts(old);
                sums[new as usize] += here;
                sums[new as usize + 1] += next;
            }
            assert_eq!(sums.pop(), Some(0.0));
            assert!(
                sums.iter().all(|sum| (sum - 1.0_f32).abs() < 1e-3),
                "{sums:?}"
            );
        }
        let white = DynamicImage::from(RgbImage::from_pixel(1001, 333, Rgb([255; 3])));
        let small = image(&white, [100, 33], Orientation::NoTransforms).to_rgb8();
        assert!(small.as_raw().iter().all(|part| *part == 255));
        // Transparent pixels have no color.
        let mut half = image::GrayAlphaImage::from_pixel(100, 100, LumaA([200, 255]));
        for x in 0..50 {
            (0..100).for_each(|y| half.put_pixel(x, y, LumaA([0, 0])));
        }
        let small = image(&half.into(), [1, 1], Orientation::NoTransforms).to_luma_alpha8();
        assert_eq!(small.get_pixel(0, 0), &LumaA([200, 128]));
    }

    #[test]
    fn sizes_fit() {
        assert_eq!(fitting([1000, 500], 100), [100, 50]);
        assert_eq!(fitting([150, 300], 100), [50, 100]);
        assert_eq!(fitting([30, 20], 100), [30, 20]);
        assert_eq!(fitting([60_000, 3], 512), [512, 1]);
    }
}
