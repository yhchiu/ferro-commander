//! Icons like in Windows Explorer.

use super::{Look, Provider, Style, Type};
use crate::programs::{
    registry::{OwnIcon, own_icon},
    windows::Real,
};
use egui::{Color32, ColorImage};
use ferro_vfs::{LocalFs, Vfs};
use image::{RgbaImage, imageops};
use std::{
    env,
    ffi::{OsString, c_void},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Component, Path, PathBuf, Prefix},
    ptr::null_mut,
};
use windows::{
    Win32::{
        Foundation::S_OK,
        Graphics::Gdi::{
            BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
            DeleteDC, DeleteObject, GdiFlush, HBITMAP, HDC, SelectObject,
        },
        Storage::FileSystem::{
            FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_FLAGS_AND_ATTRIBUTES,
            GetDriveTypeW,
        },
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize, IPersistFile, STGM_READ,
            },
            Environment::ExpandEnvironmentStringsW,
        },
        UI::{
            Controls::{IImageList, ILD_TRANSPARENT},
            Shell::{
                IShellLinkW, SHDefExtractIconW, SHFILEINFOW, SHGFI_FLAGS, SHGFI_SYSICONINDEX,
                SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW, SHGetImageList, SHIL_EXTRALARGE,
                SHIL_JUMBO, SHIL_LARGE, SHIL_SMALL, ShellLink,
            },
            WindowsAndMessaging::{DI_FLAGS, DI_MASK, DI_NORMAL, DestroyIcon, DrawIconEx, HICON},
        },
    },
    core::{Interface, PCWSTR},
};

/// Sizes that icons are made for.
const SIZES: [u32; 10] = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256];

/// The size of the icons in the list with large ones, in pixels. Those that have no larger
/// ones are in the corner of the list with the largest ones.
const EXTRA_LARGE: u32 = 48;

/// What is asked of Explorer, in one thread.
pub struct Explorer {
    _com: Com,
}

impl Explorer {
    pub fn start() -> Self {
        Self { _com: Com::start() }
    }
}

/// Makes the parts of the system that Explorer consists of usable in a thread.
pub struct Com {
    is_ready: bool,
}

impl Com {
    pub fn start() -> Self {
        // SAFETY: a call that succeeds is followed by the other one.
        let result = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self {
            is_ready: result.is_ok(),
        }
    }
}

impl Drop for Com {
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
            icon: info.map(|info| name_in_lists(&info)),
            has_own: *kind != Type::Folder && own_icon_of(&name).is_some(),
        }
    }

    fn of_file(&mut self, file: &Path) -> Option<String> {
        if !is_near(file) {
            return None;
        }
        // The system remembers icons, also those of a program that was replaced. So this
        // does not ask it for them as long as it can find them itself.
        let place = match own_icon_of(&file.to_string_lossy())? {
            OwnIcon::Inside(index) => Some((file.to_owned(), index)),
            OwnIcon::Elsewhere => {
                let is_shortcut = file
                    .extension()
                    .is_some_and(|it| it.eq_ignore_ascii_case("lnk"));
                let shortcut = is_shortcut.then(|| Shortcut::read(file)).flatten();
                let shortcut = shortcut.unwrap_or_default();
                if shortcut.places().any(|place| !is_near(place)) {
                    return None;
                }
                shortcut.place()
            }
        };
        if let Some((place, index)) = place
            && let Ok(entry) = LocalFs.stat(&LocalFs::from_native(&place))
        {
            if entry.online_only {
                return None;
            }
            // Without one, that of the type is right.
            extracted(&place, index, SIZES[0])?;
            let version = (entry.size, entry.modified);
            return Some(Place(index, &place).name(version));
        }
        let name: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
        let info = ask(
            &name,
            FILE_FLAGS_AND_ATTRIBUTES::default(),
            SHGFI_SYSICONINDEX,
        )?;
        Some(name_in_lists(&info))
    }

    fn of_program(&mut self, words: &[String]) -> Option<String> {
        self.of_file(&find_program(words.first()?)?)
    }

    fn draw(&mut self, icon: &str, style: Style) -> Option<ColorImage> {
        let image = match Place::of(icon) {
            Some(Place(index, file)) => extracted(file, index, style.pixels)?,
            None => listed(icon.parse().ok()?, style.pixels)?,
        };
        Some(to_egui(image, style.pixels))
    }
}

/// An icon in a file, by its number.
struct Place<'a>(i32, &'a Path);

impl<'a> Place<'a> {
    /// Another one for every version of the file.
    fn name(&self, version: (u64, Option<i64>)) -> String {
        let (size, modified) = (version.0, version.1.unwrap_or_default());
        format!("{}|{size}|{modified}|{}", self.0, self.1.display())
    }

    fn of(name: &'a str) -> Option<Self> {
        let mut parts = name.splitn(4, '|');
        let index = parts.next()?.parse().ok()?;
        Some(Self(index, Path::new(parts.nth(2)?)))
    }
}

/// Where a file with that name has its own icon.
fn own_icon_of(name: &str) -> Option<OwnIcon> {
    own_icon(&Real, &name[name.rfind('.')?..])
}

/// What a shortcut says about its icon.
#[derive(Default)]
pub struct Shortcut {
    /// With the number of the icon in that file
    icon: Option<(PathBuf, i32)>,
    target: Option<PathBuf>,
    arguments: String,
}

impl Shortcut {
    /// Does not look for the target.
    pub fn read(file: &Path) -> Option<Self> {
        let name: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
        let path = |text: &[u16]| {
            let text = text.split(|&letter| letter == 0).next().unwrap_or_default();
            // Some are empty, and some only have a name that the system looks for.
            let path = PathBuf::from(OsString::from_wide(text));
            path.is_absolute().then_some(path)
        };
        let (mut text, mut expanded) = ([0; 1024], [0; 1024]);
        // SAFETY: the texts end with zero, and the results have places with their sizes.
        unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            let stored: IPersistFile = link.cast().ok()?;
            stored.Load(PCWSTR(name.as_ptr()), STGM_READ).ok()?;
            let mut index = 0;
            let icon = link
                .GetIconLocation(&mut text, &mut index)
                .ok()
                .and_then(|()| {
                    ExpandEnvironmentStringsW(PCWSTR(text.as_ptr()), Some(&mut expanded));
                    path(&expanded)
                });
            text = [0; 1024];
            let target = link.GetPath(&mut text, null_mut(), 0).ok();
            let target = target.and_then(|()| path(&text));
            text = [0; 1024];
            let length = match link.GetArguments(&mut text) {
                Ok(()) => text.iter().position(|&letter| letter == 0),
                Err(_) => None,
            };
            Some(Self {
                icon: icon.map(|icon| (icon, index)),
                target,
                arguments: String::from_utf16_lossy(&text[..length.unwrap_or_default()]),
            })
        }
    }

    /// What it opens. `None` if only the system knows it.
    pub fn target(&self) -> Option<&Path> {
        self.target.as_deref()
    }

    pub fn arguments(&self) -> &str {
        &self.arguments
    }

    /// The files that it needs.
    pub fn places(&self) -> impl Iterator<Item = &Path> {
        let icon = self.icon.as_ref().map(|(file, _)| file);
        icon.into_iter().chain(&self.target).map(PathBuf::as_path)
    }

    /// `None` if only the system knows it.
    fn place(self) -> Option<(PathBuf, i32)> {
        let of_target = |target: PathBuf| match own_icon_of(&target.to_string_lossy())? {
            OwnIcon::Inside(index) => Some((target, index)),
            OwnIcon::Elsewhere => None,
        };
        self.icon.or_else(|| self.target.and_then(of_target))
    }
}

/// The file of a program, looked for as when it is started, but only on this computer.
fn find_program(name: &str) -> Option<PathBuf> {
    let has_path = name.contains(['\\', '/', ':']);
    let folders = if has_path {
        vec![PathBuf::new()]
    } else {
        let own = env::current_exe().ok();
        let own = own.and_then(|program| Some(program.parent()?.to_owned()));
        let system = env::var_os("SystemRoot").map(PathBuf::from);
        let system = system.map(|root| [root.join("System32"), root]);
        let path = env::var_os("PATH").unwrap_or_default();
        let folders = own.into_iter().chain(system.into_iter().flatten());
        folders.chain(env::split_paths(&path)).collect()
    };
    let is_there = |file: &PathBuf| is_near(file) && file.is_file();
    let files = |folder: PathBuf| [folder.join(name), folder.join(format!("{name}.exe"))];
    folders.into_iter().flat_map(files).find(is_there)
}

/// Whether a file is on this computer, so that it can be opened without waiting.
pub fn is_near(file: &Path) -> bool {
    const REMOTE: u32 = 4;
    let Some(Component::Prefix(prefix)) = file.components().next() else {
        return true;
    };
    match prefix.kind() {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
            let root = [letter, b':', b'\\', 0].map(u16::from);
            // SAFETY: the text ends with zero.
            let kind = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
            kind != REMOTE
        }
        _ => false,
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

/// The name of an icon that the system has in its lists.
fn name_in_lists(info: &SHFILEINFOW) -> String {
    // A copy, because 32-bit systems have the number at a place that cannot be borrowed.
    let index = info.iIcon;
    index.to_string()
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

/// An icon from a file, at least that large if possible.
fn extracted(file: &Path, index: i32, pixels: u32) -> Option<RgbaImage> {
    let size = SIZES.into_iter().find(|&size| size >= pixels);
    let size = size.unwrap_or(SIZES[SIZES.len() - 1]);
    let name: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
    let mut icon = HICON::default();
    // SAFETY: the name ends with zero, and there is a place for the icon.
    let result = unsafe {
        let name = PCWSTR(name.as_ptr());
        SHDefExtractIconW(name, index, 0, Some(&mut icon), None, size)
    };
    let icon = (!icon.is_invalid()).then(|| Icon(icon))?;
    // It is another success if there is none.
    (result == S_OK)
        .then(|| drawn(&icon, [size, size]))
        .flatten()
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

/// For tests: makes a shortcut. Needs the parts of the system that Explorer consists of.
#[cfg(test)]
pub fn shortcut(file: &Path, target: &Path, icon: Option<&Path>, arguments: &str) {
    let text = |path: &Path| wide(path.to_str().unwrap());
    // SAFETY: the texts end with zero.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
        link.SetPath(PCWSTR(text(target).as_ptr())).unwrap();
        link.SetArguments(PCWSTR(wide(arguments).as_ptr())).unwrap();
        if let Some(icon) = icon {
            link.SetIconLocation(PCWSTR(text(icon).as_ptr()), 0)
                .unwrap();
        }
        let link: IPersistFile = link.cast().unwrap();
        link.Save(PCWSTR(text(file).as_ptr()), true).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const RED: [u8; 3] = [200, 0, 0];
    const BLUE: [u8; 3] = [0, 0, 200];

    /// The file of an icon with 32 pixels, of which the left half can be seen. Old ones say
    /// that only with a second picture, new ones also with every pixel.
    fn icon([r, g, b]: [u8; 3], is_old: bool) -> Vec<u8> {
        let bytes: u16 = if is_old { 3 } else { 4 };
        let mut image = Vec::new();
        for value in [40_u32, 32, 64] {
            image.extend(value.to_le_bytes());
        }
        image.extend([1, 0]);
        image.extend((bytes * 8).to_le_bytes());
        image.resize(40, 0);
        for column in (0..32).flat_map(|_| 0..32) {
            let pixel = if column < 16 { [b, g, r, 255] } else { [0; 4] };
            image.extend(&pixel[..bytes.into()]);
        }
        for _ in 0..32 {
            image.extend([0, 0, 255, 255]);
        }
        let mut file = vec![0, 0, 1, 0, 1, 0, 32, 32, 0, 0, 1, 0];
        file.extend((bytes * 8).to_le_bytes());
        file.extend((image.len() as u32).to_le_bytes());
        file.extend(22_u32.to_le_bytes());
        file.extend(image);
        file
    }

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

    #[test]
    fn some_types_have_icons_in_their_files() {
        let mut explorer = Explorer::start();
        let mut has = |ending: &str| explorer.of_type(&Type::Ending(ending.into())).has_own;
        for ending in [".exe", ".EXE", ".lnk"] {
            assert!(has(ending), "{ending}");
        }
        for ending in [".txt", ".no such type", ".html", "name", ".a:b"] {
            assert!(!has(ending), "{ending}");
        }
        assert!(!explorer.of_type(&Type::Folder).has_own);
    }

    #[test]
    fn icons_in_files_are_drawn() {
        let folder = tempfile::tempdir().unwrap();
        let mut explorer = Explorer::start();
        for is_old in [true, false] {
            let file = folder.path().join(format!("{is_old}.ico"));
            let mut names = Vec::new();
            // One that is replaced has another icon at once.
            for (index, [r, g, b]) in [RED, BLUE].into_iter().enumerate() {
                let mut data = icon([r, g, b], is_old);
                data.resize(data.len() + index, 0);
                fs::write(&file, data).unwrap();
                let name = explorer.of_file(&file).unwrap();
                for pixels in [16, 32, 48] {
                    let image = explorer.draw(&name, style(pixels)).unwrap();
                    assert_eq!(image.size, [pixels as usize; 2]);
                    let row = &image.pixels[..pixels as usize];
                    println!("{is_old} {pixels}: {:?} {:?}", row[1], row[row.len() - 2]);
                    // Windows makes larger ones out of it, with slightly other colors.
                    let distance = |(a, b): (u8, u8)| a.abs_diff(b);
                    let pairs = row[1].to_array().into_iter().zip([r, g, b, 255]);
                    assert!(pairs.map(distance).max() <= Some(4), "{is_old} {pixels}");
                    assert_eq!(row[row.len() - 2], Color32::TRANSPARENT, "{is_old}");
                }
                names.push(name);
            }
            assert_ne!(names[0], names[1]);
        }
    }

    #[test]
    fn programs_have_their_own_icon() {
        let folder = tempfile::tempdir().unwrap();
        let mut explorer = Explorer::start();
        let kind = explorer.of_type(&Type::Ending(".exe".into())).icon.unwrap();
        let usual = explorer.draw(&kind, style(32)).unwrap();
        let system = std::env::var_os("windir").unwrap();
        let mut without = Vec::new();
        for name in ["regedit.exe", "notepad.exe", "explorer.exe"] {
            let program = Path::new(&system).join(name);
            let own = explorer.of_file(&program);
            let own = own.and_then(|own| explorer.draw(&own, style(32)));
            if own.is_none_or(|own| own == usual) {
                // Some versions of Windows have programs without one. Then Windows shows the
                // usual one as well.
                let program = wide(program.to_str().unwrap());
                let nothing = FILE_FLAGS_AND_ATTRIBUTES::default();
                let info = ask(&program, nothing, SHGFI_SYSICONINDEX).unwrap();
                let image = explorer.draw(&name_in_lists(&info), style(32));
                without.push((name, image == Some(usual.clone())));
            }
        }
        assert!(
            without
                .iter()
                .all(|(name, is_usual)| *name != "regedit.exe" && *is_usual),
            "{without:?}"
        );

        // That of the type stays.
        let broken = folder.path().join("broken.exe");
        fs::write(&broken, "MZ and nothing else").unwrap();
        assert_eq!(explorer.of_file(&broken), None);
        // It was there when the list was read.
        let name = explorer.of_file(&folder.path().join("gone.exe"));
        let image = name.and_then(|name| explorer.draw(&name, style(32)));
        assert!(image.is_none_or(|image| image == usual));
    }

    #[test]
    fn programs_are_found_as_when_they_are_started() {
        let mut explorer = Explorer::start();
        let mut icon = |line: &str| {
            let words = crate::toolbar::words(line).unwrap();
            let icon = explorer.of_program(&words)?;
            explorer.draw(&icon, style(20))
        };
        let system = env::var("windir").unwrap();
        let expected = icon(&format!("{system}\\regedit.exe")).unwrap();
        assert_eq!(expected.size, [20, 20]);
        for line in [
            "regedit",
            "RegEdit.exe {file}",
            &format!("\"{system}\\regedit\" /s a"),
        ] {
            assert_eq!(icon(line).as_ref(), Some(&expected), "{line}");
        }
        for line in [
            "no-such-program",
            r"C:\no\such\program.exe",
            r"\\server.example\share\a.exe",
        ] {
            assert_eq!(icon(line), None, "{line}");
        }
    }

    #[test]
    fn shortcuts_have_the_icon_of_what_they_lead_to() {
        let folder = tempfile::tempdir().unwrap();
        let mut explorer = Explorer::start();
        let path = |name: &str| folder.path().join(name);
        fs::write(path("red.ico"), icon(RED, false)).unwrap();
        fs::write(path("blue.ico"), icon(BLUE, false)).unwrap();
        // The second one says where its icon is.
        shortcut(&path("a.lnk"), &path("red.ico"), None, "");
        shortcut(
            &path("b.lnk"),
            &path("red.ico"),
            Some(&path("blue.ico")),
            "",
        );
        for (link, [r, g, b]) in [("a.lnk", RED), ("b.lnk", BLUE)] {
            let name = explorer.of_file(&path(link)).unwrap();
            let image = explorer.draw(&name, style(32)).unwrap();
            assert_eq!(
                image.pixels[1],
                Color32::from_rgb(r, g, b),
                "{link}: {name}"
            );
        }

        // The program behind it was replaced.
        let old = explorer.of_file(&path("a.lnk"));
        fs::write(path("red.ico"), [icon(BLUE, true), vec![0]].concat()).unwrap();
        let new = explorer.of_file(&path("a.lnk"));
        assert_ne!(old, new);
        let image = explorer.draw(&new.unwrap(), style(32)).unwrap();
        assert_eq!(image.pixels[1], Color32::from_rgb(0, 0, 200));

        // Those that lead to servers are not followed.
        shortcut(
            &path("c.lnk"),
            Path::new(r"\\server.example\share\a.exe"),
            None,
            "",
        );
        assert_eq!(explorer.of_file(&path("c.lnk")), None);
    }

    #[test]
    fn files_on_servers_are_not_opened() {
        assert!(!is_near(Path::new(r"\\server.example\share\a.exe")));
        assert!(!is_near(Path::new(r"\\?\UNC\server.example\share\a.exe")));
        assert!(is_near(&std::env::current_exe().unwrap()));
        let mut explorer = Explorer::start();
        let file = Path::new(r"\\server.example\share\a.exe");
        assert_eq!(explorer.of_file(file), None);
    }

    #[test]
    fn names_of_icons_tell_the_place() {
        let path = Path::new(r"C:\a b\c.dll");
        let name = Place(-5, path).name((7, Some(8)));
        let place = Place::of(&name).unwrap();
        assert_eq!((place.0, place.1), (-5, path));
        assert_ne!(name, Place(-5, path).name((7, Some(9))));
        assert!(Place::of("12").is_none());
    }
}
