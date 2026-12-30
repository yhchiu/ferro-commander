//! Icons from the theme of the desktop.

mod chosen;
mod programs;
mod theme;

use self::{programs::Programs, theme::Theme};
use super::{Look, Provider, Style, Type};
use crate::{
    picture,
    programs::desktop::{Dirs, Types},
};
use egui::{Color32, ColorImage};
use std::{
    collections::HashMap,
    env, fs,
    path::{Path, PathBuf},
};

/// In front of names of icons for programs, which have themes of their own here.
const PROGRAM: &str = "program:";

/// More than any icon needs to be read, in bytes.
const MEMORY: u64 = 64 << 20;

pub struct Themes {
    dirs: Dirs,
    /// Folders with themes, those of the user first.
    places: Vec<PathBuf>,
    /// Which themes the desktop may use, the most likely one first.
    choose: fn(&Dirs) -> Vec<String>,
    types: Types,
    /// Icons of types that have other names than the type.
    others: [HashMap<String, String>; 2],
    /// The theme of the desktop, and those that have what it does not have.
    themes: Vec<Theme>,
    /// Folders with programs that need no path.
    search: Vec<PathBuf>,
    /// Icons of programs, as soon as somebody wants one.
    programs: Option<Programs>,
}

impl Themes {
    pub fn start() -> Self {
        let dirs = Dirs::of_the_system();
        let home = env::var_os("HOME").map(|home| Path::new(&home).join(".icons"));
        let shared = dirs.data.iter().map(|dir| dir.join("icons"));
        let places = home.into_iter().chain(shared).collect();
        let search = env::var_os("PATH").unwrap_or_default();
        let search = env::split_paths(&search).collect();
        Self::read(dirs, places, chosen::names, search)
    }

    fn read(
        dirs: Dirs,
        places: Vec<PathBuf>,
        choose: fn(&Dirs) -> Vec<String>,
        search: Vec<PathBuf>,
    ) -> Self {
        let names = choose(&dirs);
        Self {
            types: Types::read(&dirs),
            others: ["icons", "generic-icons"].map(|name| dirs.values_of_types(name)),
            themes: theme::with_parents(&places, &names, theme::FILES),
            dirs,
            places,
            choose,
            search,
            programs: None,
        }
    }

    /// Names that an icon for a type can have, the best ones first.
    fn names(&self, kind: &str) -> Vec<String> {
        let mut names = Vec::new();
        for kind in self.types.with_parents(kind.to_owned()) {
            let [special, general] = self.others.each_ref().map(|others| others.get(&kind));
            names.extend(special.cloned());
            names.push(kind.replace('/', "-"));
            names.extend(general.cloned());
        }
        let family = kind.split('/').next().unwrap_or_default();
        names.push(format!("{family}-x-generic"));
        let any = ["application-octet-stream", "unknown", "text-x-generic"];
        names.extend(any.map(str::to_owned));
        names
    }
}

impl Provider for Themes {
    fn of_type(&mut self, kind: &Type) -> Look {
        let names = match kind {
            Type::Folder => ["folder", "inode-directory"].map(str::to_owned).into(),
            Type::Program => self.names("application/x-executable"),
            Type::Ending(ending) => {
                let start = if ending.starts_with('.') { "file" } else { "" };
                let kind = self.types.of(&format!("{start}{ending}"));
                let kind = kind.or_else(|| self.types.of(ending));
                self.names(kind.as_deref().unwrap_or("application/octet-stream"))
            }
        };
        // A general icon of the theme looks better among the others than a special one of
        // another theme.
        let mut themes = self.themes.iter().enumerate();
        let icon = themes.find_map(|(index, theme)| {
            let name = names.iter().find(|name| theme.has(name))?;
            Some(format!("{index}/{name}"))
        });
        Look {
            icon,
            has_own: false,
        }
    }

    fn of_file(&mut self, _: &Path) -> Option<String> {
        None
    }

    fn of_program(&mut self, words: &[String]) -> Option<String> {
        let programs = self.programs.get_or_insert_with(|| {
            let names = (self.choose)(&self.dirs);
            Programs::read(&self.dirs, &self.search, &self.places, &names)
        });
        Some(format!("{PROGRAM}{}", programs.icon(words)?))
    }

    fn draw(&mut self, icon: &str, style: Style) -> Option<ColorImage> {
        let draw = |file: PathBuf| {
            let data = with_color_of_texts(fs::read(file).ok()?, style.text);
            let picture = picture::decode(&data, style.pixels, MEMORY).ok()?;
            Some(picture::to_egui(&picture.pixels))
        };
        let icon_of_program = icon.strip_prefix(PROGRAM);
        let icon = icon_of_program.unwrap_or(icon);
        if icon.starts_with('/') {
            return draw(icon.into());
        }
        let (theme, name) = icon.split_once('/')?;
        let theme = theme.parse().ok()?;
        match icon_of_program {
            Some(_) => {
                let programs = self.programs.as_ref()?;
                programs.files(theme, name, style.pixels).find_map(draw)
            }
            None => {
                let theme: &Theme = self.themes.get(theme)?;
                theme.files(name, style.pixels).find_map(draw)
            }
        }
    }

    fn refresh(&mut self) {
        let (dirs, places) = (self.dirs.clone(), self.places.clone());
        *self = Self::read(dirs, places, self.choose, self.search.clone());
    }
}

/// Some parts of drawings for KDE have the color of texts, which only a program knows. They
/// have the colors of a light theme otherwise.
fn with_color_of_texts(mut data: Vec<u8>, color: Color32) -> Vec<u8> {
    let find = |text: &str, from: usize| {
        let text = text.as_bytes();
        let place = data[from..]
            .windows(text.len())
            .position(|part| part == text);
        place.map(|place| from + place)
    };
    let start = find("id=\"current-color-scheme\"", 0);
    if let Some(end) = start.and_then(|start| find("</style>", start)) {
        let [r, g, b, _] = color.to_array();
        let rule = format!(".ColorScheme-Text{{color:#{r:02x}{g:02x}{b:02x}}}");
        // The last rule counts.
        data.splice(end..end, rule.into_bytes());
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba, RgbaImage};
    use std::io::Cursor;

    const RED: [u8; 3] = [200, 0, 0];
    const GREEN: [u8; 3] = [0, 200, 0];
    const BLUE: [u8; 3] = [0, 0, 200];

    struct Sample {
        folder: tempfile::TempDir,
        themes: Themes,
    }

    fn style(pixels: u32) -> Style {
        let text = Color32::from_rgb(9, 8, 7);
        Style { pixels, text }
    }

    fn write(folder: &Path, name: &str, content: impl AsRef<[u8]>) {
        let path = folder.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn png(size: u32, [r, g, b]: [u8; 3]) -> Vec<u8> {
        let image = RgbaImage::from_pixel(size, size, Rgba([r, g, b, 255]));
        let mut data = Cursor::new(Vec::new());
        image.write_to(&mut data, ImageFormat::Png).unwrap();
        data.into_inner()
    }

    fn svg([r, g, b]: [u8; 3]) -> String {
        format!(
            "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 64 64'>\
             <path d='M0 0h64v64H0z' fill='rgb({r},{g},{b})'/></svg>"
        )
    }

    /// A theme with icons in 16 and 32 pixels and in all sizes.
    fn theme(parents: &str) -> String {
        format!(
            "[Icon Theme]\nName=A theme\nInherits={parents}\n\
             Directories=16/types,32/types,all/types,16/places,16/actions,missing\n\
             ScaledDirectories=16@2/types\n\n\
             [16/types]\nSize=16\nContext=MimeTypes\nType=Fixed\n\n\
             [16@2/types]\nSize=16\nScale=2\nContext=MimeTypes\nType=Fixed\n\n\
             [32/types]\nSize=32\nContext=MimeTypes\n\n\
             [all/types]\nSize=64\nMinSize=8\nMaxSize=512\nContext=MimeTypes\nType=Scalable\n\n\
             [16/places]\nSize=16\nContext=Places\nType=Fixed\n\n\
             [16/actions]\nSize=16\nContext=Actions\nType=Fixed\n"
        )
    }

    fn sample(names: fn(&Dirs) -> Vec<String>, files: &[(&str, Vec<u8>)]) -> Sample {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let globs = "50:text/x-poem:*.poem\n50:text/plain:*.txt\n50:image/png:*.png\n\
                     50:application/zip:*.zip\n50:text/x-makefile:makefile\n\
                     50:application/x-tar-gz:*.tar.gz\n50:application/gzip:*.gz\n\
                     50:application/x-special:*.special\n";
        write(root, "system/mime/globs2", globs);
        write(
            root,
            "system/mime/subclasses",
            "text/x-makefile text/x-source\n",
        );
        let general = "application/zip:package-x-generic\ntext/x-source:text-x-script\n";
        write(root, "system/mime/generic-icons", general);
        write(
            root,
            "system/mime/icons",
            "application/x-special:very-special\n",
        );
        for (name, content) in files {
            write(root, name, content);
        }
        let dirs = Dirs {
            config: Vec::new(),
            data: vec![root.join("user"), root.join("system")],
            desktops: Vec::new(),
        };
        let places = dirs.data.iter().map(|dir| dir.join("icons")).collect();
        let search = vec![root.join("bin")];
        let themes = Themes::read(dirs, places, names, search);
        Sample { folder, themes }
    }

    impl Sample {
        fn name(&mut self, ending: &str) -> String {
            let look = self.themes.of_type(&Type::Ending(ending.to_owned()));
            assert!(!look.has_own);
            look.icon.unwrap_or_default()
        }

        /// Size and color
        fn draw(&mut self, icon: &str, pixels: u32) -> Option<(usize, [u8; 3])> {
            let image = self.themes.draw(icon, style(pixels))?;
            let [r, g, b, a] = image.pixels[0].to_array();
            assert!(image.pixels.iter().all(|p| p.a() == 255) && a == 255);
            assert_eq!(image.size[0], image.size[1]);
            Some((image.size[0], [r, g, b]))
        }
    }

    fn main_theme(_: &Dirs) -> Vec<String> {
        vec!["not there".into(), "main".into(), "other".into()]
    }

    #[test]
    fn types_have_the_best_icon_of_the_first_theme() {
        let icon = |place: &'static str| (place, png(16, RED));
        let mut sample = sample(
            main_theme,
            &[
                ("system/icons/main/index.theme", theme("base").into()),
                ("system/icons/base/index.theme", theme("").into()),
                ("system/icons/hicolor/index.theme", theme("").into()),
                icon("system/icons/main/16/types/text-x-poem.png"),
                icon("system/icons/main/16/types/text-x-script.png"),
                icon("system/icons/main/16/types/text-x-generic.png"),
                icon("system/icons/main/16/places/folder.png"),
                icon("system/icons/base/16/types/text-plain.png"),
                icon("system/icons/base/16/types/package-x-generic.png"),
                icon("system/icons/base/16/types/application-x-tar-gz.png"),
                icon("system/icons/hicolor/16/types/very-special.png"),
                icon("system/icons/hicolor/16/types/image-png.png"),
                // Neither an icon for a type nor in a theme
                icon("system/icons/main/16/actions/image-png.png"),
                icon("system/icons/other/16/types/image-png.png"),
            ],
        );
        assert_eq!(sample.themes.themes.len(), 3);
        assert_eq!(sample.name(".poem"), "0/text-x-poem");
        assert_eq!(sample.name(".POEM"), "0/text-x-poem");
        assert_eq!(sample.name(".txt"), "0/text-x-generic", "of the theme");
        assert_eq!(sample.name("Makefile"), "0/text-x-script", "of a parent");
        // Whatever has no type or no icon looks like any file.
        for name in [".nothing", "unknown", ".zip", ".tar.gz", ".png", ".special"] {
            assert_eq!(sample.name(name), "0/text-x-generic");
        }
        let folder = sample.themes.of_type(&Type::Folder);
        assert_eq!(folder.icon.as_deref(), Some("0/folder"));

        // Without that, there are the other themes.
        let general = "system/icons/main/16/types/text-x-generic.png";
        fs::remove_file(sample.folder.path().join(general)).unwrap();
        assert_eq!(sample.name(".zip"), "1/package-x-generic");
        assert_eq!(sample.name(".tar.gz"), "1/application-x-tar-gz");
        assert_eq!(sample.name(".txt"), "1/text-plain");
        assert_eq!(sample.name(".png"), "2/image-png");
        assert_eq!(sample.name(".special"), "2/very-special");
        assert_eq!(sample.name(".nothing"), "");
        assert_eq!(sample.themes.of_type(&Type::Program).icon, None);
    }

    #[test]
    fn the_best_size_is_drawn() {
        let place = |size: &str| format!("system/icons/main/{size}/types/text-plain");
        let names = [
            place("16") + ".png",
            place("16@2") + ".png",
            place("32") + ".png",
            place("all") + ".svg",
        ];
        let mut sample = sample(
            main_theme,
            &[
                ("system/icons/main/index.theme", theme("").into()),
                (&names[0], png(16, RED)),
                (&names[2], png(32, GREEN)),
                (&names[3], svg(BLUE).into()),
            ],
        );
        let icon = sample.name(".txt");
        assert_eq!(sample.draw(&icon, 16), Some((16, RED)));
        assert_eq!(sample.draw(&icon, 32), Some((32, GREEN)));
        for size in [17, 24, 64, 200] {
            let expected = Some((size as usize, BLUE));
            assert_eq!(sample.draw(&icon, size), expected, "drawings have any size");
        }

        // Without it, larger ones become smaller, and small ones stay.
        fs::remove_file(sample.folder.path().join(&names[3])).unwrap();
        assert_eq!(sample.draw(&icon, 20), Some((20, GREEN)));
        assert_eq!(sample.draw(&icon, 64), Some((32, GREEN)));
        // One for sharp screens has as many pixels as a larger one.
        fs::remove_file(sample.folder.path().join(&names[2])).unwrap();
        write(sample.folder.path(), &names[1], png(32, BLUE));
        assert_eq!(sample.draw(&icon, 32), Some((32, BLUE)));

        // Broken ones are left out.
        write(sample.folder.path(), &names[1], "broken");
        assert_eq!(sample.draw(&icon, 32), Some((16, RED)));
        write(sample.folder.path(), &names[0], "<svg");
        assert_eq!(sample.draw(&icon, 32), None);
        assert_eq!(sample.draw("0/no such icon", 32), None);
        assert_eq!(sample.draw("7/text-plain", 32), None);
    }

    #[test]
    fn programs_have_the_icon_of_their_entry() {
        let sample = |main: &str, color: [u8; 3]| {
            let entry = "[Desktop Entry]\nType=Application\nName=Paint\nExec=paint %U\nIcon=";
            let theme = theme("");
            let files = [
                ("system/icons/hicolor/index.theme", theme.into_bytes()),
                ("system/icons/hicolor/16/actions/brush.png", png(16, color)),
                (
                    "system/applications/paint.desktop",
                    format!("{entry}brush").into(),
                ),
                ("bin/paint", Vec::new()),
                (main, Vec::new()),
            ];
            sample(|_| Vec::new(), &files)
        };
        let words = ["paint", "a.png"].map(str::to_owned);
        // Even if the desktop has no theme, as the types of files show
        let mut sample = sample("system/icons/x", RED);
        assert_eq!(sample.themes.of_type(&Type::Folder).icon, None);
        let icon = sample.themes.of_program(&words).unwrap();
        assert_eq!(sample.draw(&icon, 16), Some((16, RED)));

        // Another program with an icon of its own takes the place of the first one.
        let root = sample.folder.path().to_owned();
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName=x\nExec=paint\nIcon={}\n",
            root.join("own.png").display()
        );
        write(&root, "own.png", png(32, BLUE));
        write(&root, "user/applications/paint.desktop", entry);
        assert_eq!(sample.themes.of_program(&words).unwrap(), icon);
        sample.themes.refresh();
        let icon = sample.themes.of_program(&words).unwrap();
        assert_eq!(sample.draw(&icon, 16), Some((16, BLUE)));
        assert_eq!(sample.themes.of_program(&["other".to_owned()]), None);
    }

    #[test]
    fn themes_can_inherit_in_circles() {
        let mut sample = sample(
            main_theme,
            &[
                (
                    "system/icons/main/index.theme",
                    theme("a,main,b,gone").into(),
                ),
                ("system/icons/a/index.theme", theme("hicolor,b,main").into()),
                ("system/icons/b/index.theme", theme("a").into()),
                ("system/icons/hicolor/index.theme", theme("main").into()),
                ("system/icons/b/16/types/text-plain.png", png(16, RED)),
                (
                    "system/icons/hicolor/16/types/text-plain.png",
                    png(16, BLUE),
                ),
            ],
        );
        assert_eq!(sample.themes.themes.len(), 4);
        let icon = sample.name(".txt");
        assert_eq!(sample.draw(&icon, 16), Some((16, RED)));
    }

    #[test]
    fn users_can_add_icons_to_a_theme() {
        let mut sample = sample(
            main_theme,
            &[
                ("system/icons/main/index.theme", theme("").into()),
                ("system/icons/main/16/types/text-plain.png", png(16, RED)),
                ("user/icons/main/16/types/text-plain.png", png(16, BLUE)),
                ("user/icons/main/16/types/image-png.png", png(16, BLUE)),
            ],
        );
        for ending in [".txt", ".png"] {
            let icon = sample.name(ending);
            assert_eq!(sample.draw(&icon, 16), Some((16, BLUE)));
        }
    }

    #[test]
    fn without_a_theme_there_are_no_icons() {
        let icon = "system/icons/hicolor/16/types/text-plain.png";
        let hicolor = ("system/icons/hicolor/index.theme", theme("").into());
        let mut sample = sample(main_theme, &[hicolor, (icon, png(16, RED))]);
        assert_eq!(sample.name(".txt"), "", "it would be the only one");
        assert_eq!(sample.themes.of_type(&Type::Folder).icon, None);

        // One that comes later is noticed when the folder is read again.
        let root = sample.folder.path();
        write(root, "user/icons/other/index.theme", theme(""));
        sample.themes.refresh();
        assert_eq!(sample.name(".txt"), "1/text-plain");
    }

    #[test]
    fn colors_can_be_transparent() {
        let half = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 2 2'>\
                    <path d='M0 0h1v2H0z' fill='#f00' opacity='.5'/></svg>";
        let place = "system/icons/main/all/types/text-plain.svg";
        let index = ("system/icons/main/index.theme", theme("").into());
        let mut sample = sample(main_theme, &[index, (place, half.into())]);
        let icon = sample.name(".txt");
        let image = sample.themes.draw(&icon, style(16)).unwrap();
        assert_eq!(image.pixels[15], Color32::TRANSPARENT);
        let [r, g, b, a] = image.pixels[0].to_array();
        assert!(r.abs_diff(128) < 3 && a.abs_diff(128) < 3 && g == 0 && b == 0);
    }

    #[test]
    fn parts_can_have_the_color_of_texts() {
        let drawing = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 2 2'>\
             <style type='text/css' id=\"current-color-scheme\">\
             .ColorScheme-Text { color:#232629; } .ColorScheme-Highlight { color:#00c800; }\
             </style>\
             <path d='M0 0h1v2H0z' class='ColorScheme-Text' style='fill:currentColor'/>\
             <path d='M1 0h1v2H1z' class='ColorScheme-Highlight' style='fill:currentColor'/>\
             </svg>";
        let place = "system/icons/main/all/types/text-plain.svg";
        let index = ("system/icons/main/index.theme", theme("").into());
        let mut sample = sample(main_theme, &[index, (place, drawing.into())]);
        let icon = sample.name(".txt");
        for text in [Color32::from_rgb(250, 240, 1), Color32::BLACK] {
            let style = Style { pixels: 16, text };
            let image = sample.themes.draw(&icon, style).unwrap();
            assert_eq!(image.pixels[0], text);
            assert_eq!(image.pixels[15], Color32::from_rgb(0, 200, 0));
        }
        let cut = b"<svg id=\"current-color-scheme\"".to_vec();
        assert_eq!(with_color_of_texts(cut.clone(), Color32::RED), cut);
    }
}
