//! Icons like in Windows Explorer.

use super::{Look, Provider, Style, Type};
use egui::{Color32, ColorImage};
use image::{RgbaImage, imageops};
use std::{ffi::c_void, path::Path};
use windows::{
    Win32::{
        Graphics::Gdi::{
            BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
            DeleteDC, DeleteObject, GdiFlush, HBITMAP, HDC, SelectObject,
        },
        Storage::FileSystem::{
            FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_FLAGS_AND_ATTRIBUTES,
        },
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
        UI::{
            Controls::{IImageList, ILD_TRANSPARENT},
            Shell::{
                SHFILEINFOW, SHGFI_FLAGS, SHGFI_SYSICONINDEX, SHGFI_USEFILEATTRIBUTES,
                SHGetFileInfoW, SHGetImageList, SHIL_EXTRALARGE, SHIL_JUMBO, SHIL_LARGE,
                SHIL_SMALL,
            },
            WindowsAndMessaging::{DI_FLAGS, DI_MASK, DI_NORMAL, DestroyIcon, DrawIconEx, HICON},
        },
    },
    core::PCWSTR,
};

/// The size of the icons in the list with large ones, in pixels. Those that have no larger
/// ones are in the corner of the list with the largest ones.
const EXTRA_LARGE: u32 = 48;

/// What is asked of Explorer, in one thread.
pub struct Explorer {
    /// Whether the parts of the system that Explorer consists of can be used.
    is_ready: bool,
}

impl Explorer {
    pub fn start() -> Self {
        // SAFETY: this thread belongs to the icons, and a call that succeeds is followed by
        // the other one.
        let result = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self {
            is_ready: result.is_ok(),
        }
    }
}

impl Drop for Explorer {
    fn drop(&mut self) {
        if self.is_ready {
            // SAFETY: see above.
            unsafe { CoUninitialize() };
        }
    }
}

impl Provider for Explorer {
    fn of_type(&mut self, kind: &Type) -> Look {
        let (name, attributes) = match kind {
            Type::Folder => ("folder".to_owned(), FILE_ATTRIBUTE_DIRECTORY),
            _ => (name_of(kind), FILE_ATTRIBUTE_NORMAL),
        };
        let wanted = SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES;
        let info = ask(&wide(&name), attributes, wanted);
        Look {
            icon: info.map(|info| info.iIcon.to_string()),
            has_own: false,
        }
    }

    fn of_file(&mut self, _: &Path) -> Option<String> {
        None
    }

    fn draw(&mut self, icon: &str, style: Style) -> Option<ColorImage> {
        let image = listed(icon.parse().ok()?, style.pixels)?;
        Some(to_egui(image, style.pixels))
    }
}

/// A name for a file of that type. Only the last extension matters here.
fn name_of(kind: &Type) -> String {
    let ending = match kind {
        Type::Ending(ending) => ending.as_str(),
        _ => "",
    };
    // Files on servers can have names that mean something else here.
    let is_usual = |ending: &&str| !ending.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']);
    let dot = ending.rfind('.').map(|dot| &ending[dot..]);
    format!("file{}", dot.filter(is_usual).unwrap_or_default())
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// `name` ends with zero.
fn ask(
    name: &[u16],
    attributes: FILE_FLAGS_AND_ATTRIBUTES,
    wanted: SHGFI_FLAGS,
) -> Option<SHFILEINFOW> {
    let mut info = SHFILEINFOW::default();
    let size = size_of_val(&info) as u32;
    let name = PCWSTR(name.as_ptr());
    // SAFETY: the name ends with zero, and the size is that of the place for the result.
    let result = unsafe { SHGetFileInfoW(name, attributes, Some(&mut info), size, wanted) };
    (result != 0).then_some(info)
}

/// An icon from the lists of the system, at least that large if there is one.
fn listed(index: i32, pixels: u32) -> Option<RgbaImage> {
    let lists = [SHIL_SMALL, SHIL_LARGE, SHIL_EXTRALARGE, SHIL_JUMBO];
    let get = |list: u32| {
        // SAFETY: there are places for the results, and the icon is destroyed after it was
        // drawn.
        unsafe {
            let list: IImageList = SHGetImageList(list as i32).ok()?;
            let (mut width, mut height) = (0, 0);
            list.GetIconSize(&mut width, &mut height).ok()?;
            let icon = Icon(list.GetIcon(index, ILD_TRANSPARENT.0).ok()?);
            drawn(&icon, [width.try_into().ok()?, height.try_into().ok()?])
        }
    };
    let mut best = None;
    for list in lists {
        let Some(image) = get(list) else { continue };
        if list == SHIL_JUMBO && best.is_some() && is_in_corner(&image) {
            break;
        }
        let is_enough = image.width() >= pixels;
        best = Some(image);
        if is_enough {
            break;
        }
    }
    best
}

/// Whether there is only a smaller icon in the corner.
fn is_in_corner(image: &RgbaImage) -> bool {
    let is_outside = |(x, y, _): &(u32, u32, &image::Rgba<u8>)| *x.max(y) >= EXTRA_LARGE;
    let outside = image.enumerate_pixels().filter(is_outside);
    outside.into_iter().all(|(_, _, pixel)| pixel.0[3] == 0)
}

/// Makes it smaller if necessary. The colors have been multiplied with how opaque they are.
fn to_egui(image: RgbaImage, pixels: u32) -> ColorImage {
    let (width, height) = image.dimensions();
    let largest = width.max(height);
    let image = if largest > pixels {
        let side = |side: u32| (side * pixels).div_ceil(largest).max(1);
        let filter = imageops::FilterType::Triangle;
        imageops::resize(&image, side(width), side(height), filter)
    } else {
        image
    };
    let color = |pixel: &image::Rgba<u8>| {
        let [r, g, b, a] = pixel.0;
        Color32::from_rgba_premultiplied(r.min(a), g.min(a), b.min(a), a)
    };
    let size = [image.width() as usize, image.height() as usize];
    ColorImage::new(size, image.pixels().map(color).collect())
}

struct Icon(HICON);

impl Drop for Icon {
    fn drop(&mut self) {
        // SAFETY: nobody else has it.
        let _ = unsafe { DestroyIcon(self.0) };
    }
}

/// The pixels of an icon, multiplied with how opaque they are.
fn drawn(icon: &Icon, [width, height]: [u32; 2]) -> Option<RgbaImage> {
    let mut canvas = Canvas::new(width, height)?;
    let mut pixels = canvas.draw(icon, DI_NORMAL)?;
    // Old icons only have a second picture, which is white where one can see through.
    if pixels.iter().all(|[.., alpha]| *alpha == 0) {
        let mask = canvas.draw(icon, DI_MASK)?;
        for (pixel, [mask, ..]) in pixels.iter_mut().zip(mask) {
            *pixel = match mask {
                0 => [pixel[0], pixel[1], pixel[2], 255],
                _ => [0; 4],
            };
        }
    }
    let pixels = pixels.into_iter().flat_map(|[b, g, r, a]| [r, g, b, a]);
    RgbaImage::from_raw(width, height, pixels.collect())
}

/// A picture that the system draws into.
struct Canvas {
    context: HDC,
    bitmap: HBITMAP,
    size: [u32; 2],
    /// Four bytes each, from the top to the bottom.
    pixels: *mut [u8; 4],
}

impl Canvas {
    fn new(width: u32, height: u32) -> Option<Self> {
        let header = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width.try_into().ok()?,
            // Negative ones begin at the top.
            biHeight: -i32::try_from(height).ok()?,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        };
        let info = BITMAPINFO {
            bmiHeader: header,
            ..Default::default()
        };
        let mut pixels = std::ptr::null_mut::<c_void>();
        // SAFETY: the description is complete, and there is a place for the address. Both
        // are given back when this is dropped.
        unsafe {
            let context = CreateCompatibleDC(None);
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut pixels, None, 0);
            let canvas = Self {
                context,
                bitmap: bitmap.unwrap_or_default(),
                size: [width, height],
                pixels: pixels.cast(),
            };
            if context.is_invalid() || pixels.is_null() {
                return None;
            }
            SelectObject(context, canvas.bitmap.into());
            Some(canvas)
        }
    }

    fn draw(&mut self, icon: &Icon, what: DI_FLAGS) -> Option<Vec<[u8; 4]>> {
        let [width, height] = self.size;
        let count = width as usize * height as usize;
        // SAFETY: there are that many pixels, and nobody else uses them. What was drawn is
        // in them after the last call.
        unsafe {
            self.pixels.write_bytes(0, count);
            let size = [width as i32, height as i32];
            DrawIconEx(self.context, 0, 0, icon.0, size[0], size[1], 0, None, what).ok()?;
            let _ = GdiFlush();
            Some(std::slice::from_raw_parts(self.pixels, count).to_vec())
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: nobody else has them. The bitmap can go once nothing draws into it.
        unsafe {
            let _ = DeleteDC(self.context);
            let _ = DeleteObject(self.bitmap.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style(pixels: u32) -> Style {
        let text = Color32::WHITE;
        Style { pixels, text }
    }

    /// How many pixels are opaque and how many cannot be seen, in percent.
    fn parts(image: &ColorImage) -> [usize; 2] {
        let all = image.pixels.len();
        let count = |alpha: u8| image.pixels.iter().filter(|p| p.a() == alpha).count();
        [count(255), count(0)].map(|count| count * 100 / all)
    }

    #[test]
    fn types_have_icons_in_all_sizes() {
        let mut explorer = Explorer::start();
        let ending = |text: &str| Type::Ending(text.into());
        let kinds = [
            Type::Folder,
            ending(".txt"),
            ending(".exe"),
            ending(".no such type"),
            ending("name without ending"),
            ending(".tar.gz"),
            ending(".a:b"),
        ];
        let mut looks = Vec::new();
        for kind in &kinds {
            let look = explorer.of_type(kind);
            let icon = look.icon.clone().unwrap();
            for pixels in [16, 20, 24, 32, 40, 48, 64, 128, 256] {
                let image = explorer.draw(&icon, style(pixels)).unwrap();
                let size = image.size[0].max(image.size[1]);
                let [opaque, invisible] = parts(&image);
                println!("{kind:?} {pixels}: {size}, {opaque} % and {invisible} %");
                // Icons without larger ones stay as they are.
                assert!(size == pixels as usize || (size >= 32 && size < pixels as usize));
                assert!(opaque > 10 && invisible > 5, "{kind:?} in {pixels}");
            }
            looks.push(look);
        }
        assert_ne!(looks[0], looks[1]);
        assert_eq!(looks[3], looks[4], "both are files without a type");
        assert_eq!(looks[3], looks[6]);
    }

    #[test]
    fn unknown_icons_are_not_drawn() {
        let mut explorer = Explorer::start();
        assert!(explorer.draw("", style(16)).is_none());
        assert!(explorer.draw("1234567", style(16)).is_none());
        assert!(explorer.draw("-5", style(16)).is_none());
    }

    #[test]
    fn small_icons_in_a_corner_are_noticed() {
        let mut image = RgbaImage::new(256, 256);
        image.put_pixel(47, 47, image::Rgba([1, 2, 3, 255]));
        assert!(is_in_corner(&image));
        image.put_pixel(48, 0, image::Rgba([1, 2, 3, 255]));
        assert!(!is_in_corner(&image));
    }

    #[test]
    fn colors_stay_the_same() {
        let color = image::Rgba([100, 50, 0, 128]);
        let image = RgbaImage::from_pixel(32, 16, color);
        let small = to_egui(image, 16);
        assert_eq!(small.size, [16, 8]);
        let expected = Color32::from_rgba_premultiplied(100, 50, 0, 128);
        assert!(small.pixels.iter().all(|pixel| *pixel == expected));
    }
}
