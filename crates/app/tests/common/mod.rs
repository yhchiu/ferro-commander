//! Operates the window like a user, without a screen.
#![allow(dead_code, reason = "not every test uses everything")]

pub mod fonts;
pub mod player;
pub mod server;

use egui::{Color32, ColorImage, Key, Modifiers, ViewportCommand, accesskit::Role};
use egui_kittest::{Harness, kittest::Queryable};
use egui_software_backend::{ColorFieldOrder, EguiSoftwareRender};
use ferro_app::{
    App, Options,
    dragging::{DragOut, Dragging, End},
    drives::Provider,
    fonts::Place,
    icons::{self, Look, Style, Type},
    placing::{self, Desktop, Screen},
    plugins::Folders,
    programs::{self, Offer, Registered},
    remarks::{self, Remarks},
    secrets::Secrets,
    settings::{Settings, Storage},
    system_menu::SystemMenu,
    theme::{self, Palette},
    unfinished::Notes,
};
use ferro_temporary::Store;
use ferro_vfs::{ErrorKind, Result};
use ferro_volumes::{Kind, Protection, Volume};
use std::{
    collections::BTreeMap,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use tempfile::TempDir;

pub const CTRL: Modifiers = Modifiers::COMMAND;
pub const ALT: Modifiers = Modifiers::ALT;
pub const SHIFT: Modifiers = Modifiers::SHIFT;
pub const CTRL_SHIFT: Modifiers = CTRL.plus(SHIFT);
pub const ALT_SHIFT: Modifiers = ALT.plus(SHIFT);

/// Decides about temporary files for all windows of a test program, because their plugins
/// cannot have different ones.
pub fn temporary() -> Arc<Store> {
    static STORE: LazyLock<Arc<Store>> = LazyLock::new(|| {
        let store = Arc::<Store>::default();
        ferro_temporary::install(store.clone());
        store
    });
    STORE.clone()
}

/// Whether this program has a file open, even if that was deleted meanwhile.
#[cfg(target_os = "linux")]
pub fn is_in_use(path: &Path) -> bool {
    let open = fs::read_dir("/proc/self/fd").unwrap();
    let files = open.filter_map(|file| fs::read_link(file.ok()?.path()).ok());
    let path = path.display().to_string();
    files
        .into_iter()
        .any(|file| file.display().to_string().starts_with(&path))
}

/// Drives that exist only here.
#[derive(Default)]
pub struct FakeDrives(pub Mutex<Vec<Volume>>);

impl FakeDrives {
    pub const PASSWORD: &str = "correct horse";

    pub fn add(&self, label: &str, folder: &Path, is_mounted: bool) {
        self.0.lock().unwrap().push(Volume {
            id: label.into(),
            label: label.into(),
            device: "/dev/sdx1".into(),
            file_system: "vfat".into(),
            kind: Kind::Removable,
            size: 32 << 30,
            mount_point: is_mounted.then(|| folder.to_owned()),
            protection: Protection::None,
            can_mount: !is_mounted,
            can_unmount: is_mounted,
            can_eject: true,
        });
    }

    /// Adds a drive that needs [`Self::PASSWORD`].
    pub fn add_locked(&self, label: &str, folder: &Path) {
        self.add(label, folder, false);
        let volume = &mut self.0.lock().unwrap()[0];
        volume.file_system = folder.to_str().unwrap().into();
        (volume.protection, volume.can_mount) = (Protection::Locked, false);
    }

    fn change<T>(&self, id: &str, change: impl FnOnce(&mut Vec<Volume>, usize) -> T) -> Result<T> {
        let mut volumes = self.0.lock().unwrap();
        let index = volumes.iter().position(|volume| volume.id == id);
        Ok(change(&mut volumes, index.ok_or(ErrorKind::NotFound)?))
    }
}

impl Provider for FakeDrives {
    fn list(&self) -> Vec<Volume> {
        self.0.lock().unwrap().clone()
    }
    fn mount(&self, id: &str) -> Result<PathBuf> {
        self.change(id, |volumes, index| {
            let volume = &mut volumes[index];
            // The tests keep the files of an unmounted drive next to its name.
            let folder = PathBuf::from(volume.file_system.clone());
            volume.mount_point = Some(folder.clone());
            (volume.can_mount, volume.can_unmount) = (false, true);
            folder
        })
    }
    fn unlock(&self, id: &str, password: &str) -> Result<PathBuf> {
        if password != Self::PASSWORD {
            return Err(ErrorKind::AuthFailed.into());
        }
        self.change(id, |volumes, index| {
            volumes[index].protection = Protection::Unlocked;
        })?;
        self.mount(id)
    }
    fn unmount(&self, id: &str) -> Result<()> {
        self.change(id, |volumes, index| {
            let volume = &mut volumes[index];
            volume.mount_point = None;
            let is_protected = volume.protection != Protection::None;
            if is_protected {
                volume.protection = Protection::Locked;
            }
            (volume.can_mount, volume.can_unmount) = (!is_protected, false);
        })
    }
    fn eject(&self, id: &str) -> Result<()> {
        self.change(id, |volumes, index| drop(volumes.remove(index)))
    }
}

/// Programs that exist only here, and what became of them.
pub struct FakePrograms {
    pub names: Mutex<Vec<&'static str>>,
    /// Programs for films, and whether they take addresses. The first one is the usual one.
    pub players: Mutex<Vec<(&'static str, bool)>>,
    /// Name of the program and the file.
    pub started: Mutex<Vec<(String, PathBuf)>>,
    /// Name of the program and the address.
    pub played: Mutex<Vec<(String, String)>>,
    /// The addresses of subtitles for the last of them.
    pub subtitles: Mutex<Vec<String>>,
    /// Files for the dialog of the system, if there is one.
    pub asked: Mutex<Option<Vec<PathBuf>>>,
    /// Pages in the browser, if there is one.
    pub pages: Mutex<Option<Vec<String>>>,
    /// Files that were opened with their usual programs, if there are any.
    pub opened: Mutex<Option<Vec<PathBuf>>>,
}

impl Default for FakePrograms {
    fn default() -> Self {
        Self {
            names: Mutex::new(vec!["Writer", "Painter", "Player"]),
            players: Mutex::new(vec![("Cinema", true), ("Projector", false)]),
            started: Mutex::default(),
            played: Mutex::default(),
            subtitles: Mutex::default(),
            asked: Mutex::new(Some(Vec::new())),
            pages: Mutex::new(Some(Vec::new())),
            opened: Mutex::default(),
        }
    }
}

impl programs::Provider for FakePrograms {
    /// The first one is the usual one, and the last one is for something else.
    fn offer(&self, name: &str, is_text: &dyn Fn() -> bool) -> Offer {
        let names = self.names.lock().unwrap();
        let is_known = name.ends_with(".txt") || is_text();
        let program = |(index, name): (usize, &&str)| Registered {
            name: (*name).to_owned(),
            is_usual: is_known && index == 0,
            fits: is_known && index + 1 < names.len(),
            line: String::new(),
            in_terminal: false,
            takes_addresses: false,
            id: (*name).to_owned(),
        };
        let mut programs: Vec<_> = names.iter().enumerate().map(program).collect();
        let is_film = ferro_app::playing::is_playable(name);
        if is_film {
            let players = self.players.lock().unwrap();
            let player = |(index, (name, takes_addresses)): (usize, &(&str, bool))| Registered {
                name: (*name).to_owned(),
                is_usual: index == 0,
                fits: true,
                line: String::new(),
                in_terminal: false,
                takes_addresses: *takes_addresses,
                id: (*name).to_owned(),
            };
            programs.splice(0..0, players.iter().enumerate().map(player));
        }
        let kind = [(is_known, "text"), (is_film, "film")];
        let kind = kind.into_iter().find(|(is_it, _)| *is_it);
        Offer {
            programs,
            kind: kind.map(|(_, kind)| kind.to_owned()),
        }
    }
    fn offer_for_folders(&self) -> Offer {
        let program = |name: &str, is_usual| Registered {
            name: name.to_owned(),
            is_usual,
            fits: is_usual,
            line: String::new(),
            in_terminal: false,
            takes_addresses: false,
            id: name.to_owned(),
        };
        let others = self.names.lock().unwrap();
        let others = others.iter().map(|name| program(name, false));
        Offer {
            programs: std::iter::once(program("Folders", true))
                .chain(others)
                .collect(),
            kind: None,
        }
    }
    fn start(&self, program: &Registered, file: &Path) -> io::Result<()> {
        if program.name == "Player" {
            return Err(io::ErrorKind::NotFound.into());
        }
        let started = (program.name.clone(), file.to_owned());
        self.started.lock().unwrap().push(started);
        Ok(())
    }
    fn play(&self, program: &Registered, address: &str, subtitles: &[String]) -> io::Result<()> {
        let played = (program.name.clone(), address.to_owned());
        *self.subtitles.lock().unwrap() = subtitles.to_vec();
        self.played.lock().unwrap().push(played);
        Ok(())
    }
    fn has_dialog(&self) -> bool {
        self.asked.lock().unwrap().is_some()
    }
    fn ask(&self, file: &Path, _: Option<usize>) -> io::Result<()> {
        let mut asked = self.asked.lock().unwrap();
        let asked = asked.as_mut().ok_or(io::ErrorKind::NotFound)?;
        asked.push(file.to_owned());
        Ok(())
    }
    fn open(&self, file: &Path) -> io::Result<()> {
        let mut opened = self.opened.lock().unwrap();
        let opened = opened.as_mut().ok_or(io::ErrorKind::NotFound)?;
        opened.push(file.to_owned());
        Ok(())
    }
    fn browse(&self, address: &str) -> io::Result<()> {
        let mut pages = self.pages.lock().unwrap();
        let pages = pages.as_mut().ok_or(io::ErrorKind::NotFound)?;
        pages.push(address.to_owned());
        Ok(())
    }
    fn can_change_usual(&self) -> bool {
        true
    }
    fn make_usual(&self, _: &str, program: &Registered) -> io::Result<()> {
        let mut names = self.names.lock().unwrap();
        let index = names.iter().position(|name| *name == program.name);
        names[..=index.unwrap()].rotate_right(1);
        Ok(())
    }
}

/// Other programs that take files.
#[derive(Clone)]
pub struct FakeOthers {
    /// Where dragging ends.
    pub end: Arc<Mutex<End>>,
    pub taken: Arc<Mutex<Vec<Vec<PathBuf>>>>,
    /// Files for the menu of the system. Without it, there is a failure.
    pub menus: Arc<Mutex<Option<Vec<Vec<PathBuf>>>>>,
    /// Where the mouse is, as only the system knows it.
    mouse: Arc<Mutex<Option<egui::Pos2>>>,
}

/// Who tells about files that other programs drag across the window.
#[derive(Debug, Clone, Copy)]
pub enum Way {
    /// The library for windows. The place is asked from the system.
    Library,
    /// The system tells everything.
    System,
}

impl DragOut for FakeOthers {
    fn drag(&self, files: Vec<PathBuf>, context: &egui::Context) {
        self.taken.lock().unwrap().push(files.clone());
        Dragging::ended(context, *self.end.lock().unwrap(), files);
    }
}

impl SystemMenu for FakeOthers {
    fn show(&self, files: &[PathBuf]) -> io::Result<()> {
        let mut menus = self.menus.lock().unwrap();
        let menus = menus.as_mut().ok_or(io::ErrorKind::NotFound)?;
        menus.push(files.to_owned());
        Ok(())
    }
}

/// What a system was asked about its icons.
#[derive(Default)]
pub struct Asked {
    pub types: Vec<Type>,
    pub files: Vec<PathBuf>,
    /// Words of command lines with spaces between them.
    pub programs: Vec<String>,
    pub drawn: Vec<(String, u32)>,
    pub refreshed: usize,
}

/// Icons that fill a square with one color. Those of types have the name of the type.
/// Files called `*.exe` have icons in them, which have the names of the files.
#[derive(Clone, Default)]
pub struct FakeIcons {
    pub asked: Arc<Mutex<Asked>>,
    /// Holds everything up while a test has it.
    pub gate: Arc<Mutex<()>>,
    /// How long it takes to find the icon in a file.
    pub delay: Arc<Mutex<Duration>>,
}

impl FakeIcons {
    pub fn color(icon: &str) -> Color32 {
        let mut hasher = DefaultHasher::new();
        icon.hash(&mut hasher);
        let [a, b, c, ..] = hasher.finish().to_le_bytes();
        Color32::from_rgb(a, b, c)
    }

    pub fn name(kind: &Type) -> &str {
        match kind {
            Type::Folder => "folder",
            Type::Program => "program",
            Type::Ending(ending) => ending,
        }
    }

    pub fn start(&self) -> icons::Start {
        let icons = self.clone();
        Box::new(|| Box::new(icons))
    }

    fn asked(&self) -> MutexGuard<'_, Asked> {
        drop(self.gate.lock().unwrap());
        self.asked.lock().unwrap()
    }
}

impl icons::Provider for FakeIcons {
    fn of_type(&mut self, kind: &Type) -> Look {
        self.asked().types.push(kind.clone());
        let name = Self::name(kind);
        assert_ne!(name, ".crash", "something is wrong in a part of the system");
        Look {
            icon: (name != ".strange").then(|| name.to_owned()),
            has_own: name == ".exe",
        }
    }
    fn of_file(&mut self, file: &Path) -> Option<String> {
        self.asked().files.push(file.to_owned());
        std::thread::sleep(*self.delay.lock().unwrap());
        let version = fs::read_to_string(file).unwrap();
        let name = file.file_name().unwrap().to_str().unwrap();
        (version != "broken").then(|| format!("{name} {version}"))
    }
    fn of_program(&mut self, words: &[String]) -> Option<String> {
        self.asked().programs.push(words.join(" "));
        std::thread::sleep(*self.delay.lock().unwrap());
        let version = fs::read_to_string(&words[0]).ok()?;
        let name = Path::new(&words[0]).file_name()?.to_str()?;
        Some(format!("{name} {version}"))
    }
    fn draw(&mut self, icon: &str, style: Style) -> Option<ColorImage> {
        let pixels = style.pixels;
        self.asked().drawn.push((icon.to_owned(), pixels));
        let color = Self::color(icon);
        Some(ColorImage::filled([pixels as usize; 2], color))
    }
    fn refresh(&mut self) {
        self.asked().refreshed += 1;
    }
}

/// What the system says about files in a test, by their names.
#[derive(Clone, Default)]
pub struct FakeRemarks {
    pub known: Arc<Mutex<BTreeMap<String, Remarks>>>,
    pub asked: Arc<Mutex<Vec<String>>>,
    /// There is no answer as long as a test holds this.
    pub gate: Arc<Mutex<()>>,
}

impl FakeRemarks {
    pub fn start(&self) -> remarks::Start {
        let remarks = self.clone();
        Box::new(|| Box::new(remarks))
    }
}

impl remarks::Provider for FakeRemarks {
    fn about(&mut self, file: &remarks::File) -> Remarks {
        let name = file.path.file_name().unwrap().to_str().unwrap();
        self.asked.lock().unwrap().push(name.to_owned());
        assert_ne!(
            name, "crash.txt",
            "something is wrong in a part of the system"
        );
        drop(self.gate.lock().unwrap());
        let known = self.known.lock().unwrap();
        known.get(name).cloned().unwrap_or_default()
    }
}

/// A keyring that exists only here.
#[derive(Default)]
pub struct FakeSecrets(pub Mutex<BTreeMap<u64, String>>);

impl Secrets for FakeSecrets {
    fn load(&self, site: u64) -> Result<Option<String>> {
        Ok(self.0.lock().unwrap().get(&site).cloned())
    }
    fn save(&self, site: u64, _: &str, secret: &str) -> Result<()> {
        self.0.lock().unwrap().insert(site, secret.into());
        Ok(())
    }
    fn remove(&self, site: u64) -> Result<()> {
        self.0.lock().unwrap().remove(&site);
        Ok(())
    }
}

/// How long it usually takes to draw the windows while their lists scroll. They take
/// turns, so that whatever else the computer does slows down both of them.
pub fn frames(mut windows: [&mut Window; 2]) -> [Duration; 2] {
    let mut times = [Vec::new(), Vec::new()];
    for _ in 0..40 {
        for (window, times) in windows.iter_mut().zip(&mut times) {
            window.queue(Key::PageDown);
            let start = Instant::now();
            window.step();
            times.push(start.elapsed());
        }
    }
    times.map(|mut times| {
        times.sort();
        times[times.len() / 2]
    })
}

/// Writes a file. It is hidden if its name starts with a dot, on Windows too.
fn write(path: &Path, content: &str) {
    let mut options = fs::File::options();
    options.write(true).create(true);
    #[cfg(windows)]
    if path.file_name().unwrap().to_string_lossy().starts_with('.') {
        const HIDDEN: u32 = 2;
        std::os::windows::fs::OpenOptionsExt::attributes(&mut options, HIDDEN);
    }
    let mut file = options.open(path).unwrap();
    file.write_all(content.as_bytes()).unwrap();
}

/// Creates the folder of a file. Folders are hidden if their names start with a dot,
/// on Windows too.
fn create_parents(path: &Path) {
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent).unwrap();
    #[cfg(windows)]
    if parent
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with('.')
    {
        let mut command = std::process::Command::new("attrib");
        assert!(command.arg("+h").arg(parent).status().unwrap().success());
    }
}

/// Makes an archive. Names that end with a slash are folders, and `->` in the contents means a link.
/// A tar archive, which has no checksums for the contents of files.
pub fn tar(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = Vec::new();
    for (name, data) in files {
        let mut header = [0; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[100..108].copy_from_slice(b"0000644\0");
        header[124..136].copy_from_slice(format!("{:011o}\0", data.len()).as_bytes());
        header[136..148].copy_from_slice(b"00000000000\0");
        header[148..156].fill(b' ');
        header[156] = b'0';
        header[257..265].copy_from_slice(b"ustar\x0000");
        let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
        header[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
        archive.extend(header);
        archive.extend(*data);
        archive.resize(archive.len().next_multiple_of(512), 0);
    }
    archive
}

/// So many bytes that cannot be made smaller.
pub fn noise(len: usize) -> Vec<u8> {
    let mut state = 1u64;
    let next = |_| {
        state = state.wrapping_mul(6_364_136_223_846_793_005);
        state = state.wrapping_add(1);
        (state >> 56) as u8
    };
    (0..len).map(next).collect()
}

/// A packed archive in which every file needs all that comes before it.
pub fn tar_zst(files: &[(&str, &[u8])]) -> Vec<u8> {
    zstd::encode_all(&*tar(files), 1).unwrap()
}

pub fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    zip_with(files, zip::write::SimpleFileOptions::default())
}

pub fn zip_with(files: &[(&str, &[u8])], options: zip::write::SimpleFileOptions) -> Vec<u8> {
    let time = zip::DateTime::from_date_and_time(2009, 2, 13, 23, 31, 30).unwrap();
    let options = options.last_modified_time(time);
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, data) in files {
        if name.ends_with('/') {
            zip.add_directory(*name, options).unwrap();
        } else if let Some(target) = data.strip_prefix(b"->") {
            let target = str::from_utf8(target).unwrap();
            zip.add_symlink(*name, target, options).unwrap();
        } else {
            zip.start_file(*name, options).unwrap();
            zip.write_all(data).unwrap();
        }
    }
    zip.finish().unwrap().into_inner()
}

fn file_name_of_library(library: &str) -> String {
    use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
    format!("{DLL_PREFIX}{library}{DLL_SUFFIX}")
}

/// A desktop with the window where the test wants it. It can be changed at any time.
#[derive(Clone, Default)]
pub struct FakeDesktop(Arc<Mutex<Option<placing::Look>>>);

impl FakeDesktop {
    pub fn set(&self, corner: [f32; 2], is_maximized: bool) {
        let frame = egui::Rect::from_min_size(corner.into(), egui::vec2(1216.0, 800.0));
        *self.0.lock().unwrap() = Some(placing::Look {
            frame,
            corner: (!is_maximized).then_some(frame.min),
            is_maximized,
            is_minimized: false,
        });
    }
}

impl Desktop for FakeDesktop {
    fn look(&mut self) -> Option<placing::Look> {
        *self.0.lock().unwrap()
    }

    fn screens(&self) -> Vec<Screen> {
        let whole = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 1080.0));
        vec![Screen {
            whole,
            usable: whole,
            scale: 1.0,
        }]
    }
}

pub struct Window {
    harness: Harness<'static, Option<App>>,
    /// Contains `left` and `right`, which the panes show.
    pub folder: TempDir,
    pub drives: Arc<FakeDrives>,
    pub secrets: Arc<FakeSecrets>,
    pub programs: Arc<FakePrograms>,
    pub desktop: FakeDesktop,
    pub others: FakeOthers,
    pub icons: FakeIcons,
    pub remarks: FakeRemarks,
    /// The text in it.
    pub clipboard: String,
    /// Whether the next picture is the last one, if the program does not mind.
    is_closing: bool,
    pub is_closed: bool,
    /// How many seconds pass from one picture to the next, if not as many as usual.
    pub pace: Option<f64>,
}

impl Window {
    /// Opens a window. `files` are names with contents, all below `left`.
    /// Names that end with a slash are folders.
    pub fn new(files: &[(&str, &str)]) -> Self {
        Self::with_settings(files, Settings::default())
    }

    pub fn with_settings(files: &[(&str, &str)], mut settings: Settings) -> Self {
        // The name is short, so that paths always fit above the panes.
        let mut folder = tempfile::Builder::new();
        let folder = folder.prefix("t").rand_bytes(5).tempdir().unwrap();
        for side in ["left", "right", "config"] {
            fs::create_dir(folder.path().join(side)).unwrap();
        }
        for (name, content) in files {
            let path = folder.path().join("left").join(name);
            if name.ends_with('/') {
                fs::create_dir_all(path).unwrap();
            } else {
                create_parents(&path);
                write(&path, content);
            }
        }
        if settings.language == Default::default() {
            settings.language = ferro_app::i18n::Language::English;
        }
        let storage = Storage::new(folder.path().join("config"));
        storage.save("settings.json", &settings).unwrap();
        Self::open(folder, Arc::default())
    }

    fn open(folder: TempDir, secrets: Arc<FakeSecrets>) -> Self {
        Self::open_as(folder, secrets, &["left", "right"], None)
    }

    /// Opens a window for pictures: with the fonts of the system, in the
    /// resolution of a modern screen.
    pub fn open_for_pictures(folder: TempDir, sides: [&str; 2], size: [f32; 2]) -> Self {
        let mut window = Self::open_as(folder, Arc::default(), &sides, Some(size));
        // Reading the fonts takes a moment.
        let start = Instant::now();
        window.wait("fonts", |_| start.elapsed() > Duration::from_secs(3));
        window
    }

    fn open_as(
        folder: TempDir,
        secrets: Arc<FakeSecrets>,
        sides: &[&str],
        picture: Option<[f32; 2]>,
    ) -> Self {
        let drives = Arc::new(FakeDrives::default());
        let provider = drives.clone();
        let programs = Arc::new(FakePrograms::default());
        let desktop = FakeDesktop::default();
        let others = FakeOthers {
            end: Arc::new(Mutex::new(End::Elsewhere)),
            taken: Arc::default(),
            menus: Arc::new(Mutex::new(Some(Vec::new()))),
            mouse: Arc::default(),
        };
        let icons = FakeIcons::default();
        let remarks = FakeRemarks::default();
        // Cargo puts the libraries of plugins next to the tests.
        let program = std::env::current_exe().unwrap();
        let mut plugins = program.parent().unwrap().to_owned();
        let own = folder.path().join("config/plugins");
        if picture.is_some() {
            // Only those that are in the packages.
            let packaged = folder.path().join("plugins");
            fs::create_dir(&packaged).unwrap();
            for name in [
                "archive", "ftp", "nfs", "rclone", "s3", "sftp", "smb", "webdav",
            ] {
                let file = file_name_of_library(&format!("ferro_plugin_{name}"));
                fs::copy(plugins.join(&file), packaged.join(&file)).unwrap();
            }
            plugins = packaged;
        }
        let mut options = Some(Options {
            storage: Storage::new(folder.path().join("config")),
            folders: sides.iter().map(|side| folder.path().join(side)).collect(),
            drives: Box::new(move |_| provider),
            plugins: Folders {
                own: Some(own),
                shipped: vec![plugins],
            },
            temporary: temporary(),
            unfinished: Some(Arc::new(Notes::new(
                folder.path().join("config/unfinished"),
            ))),
            secrets: secrets.clone(),
            programs: programs.clone(),
            drag_out: Some(Box::new(others.clone())),
            pointer: Some({
                let mouse = others.mouse.clone();
                Box::new(move || mouse.lock().unwrap().map(Into::into))
            }),
            system_menu: Some(Box::new(others.clone())),
            icons: Some(icons.start()),
            remarks: Some(remarks.start()),
            window: Some(Box::new(desktop.clone())),
            desktop: picture.is_some(),
            fonts: Place::Folder(folder.path().join("fonts")),
        });
        let harness = Harness::builder()
            .with_size(picture.unwrap_or([1200.0, 760.0]))
            .with_pixels_per_point(if picture.is_some() { 2.0 } else { 1.0 })
            .with_max_steps(200)
            .renderer(EguiSoftwareRender::new(ColorFieldOrder::Rgba))
            .build_ui_state(
                move |ui, app: &mut Option<App>| match app {
                    Some(app) => {
                        app.before_frame();
                        if ui.input(|input| input.viewport().visible()) != Some(false) {
                            app.show(ui);
                        }
                    }
                    // The fonts can be used in the next frame at the earliest.
                    None => {
                        let options = options.take().unwrap();
                        *app = Some(App::new(ui.ctx(), options));
                    }
                },
                None,
            );
        let mut window = Self {
            harness,
            folder,
            drives,
            secrets,
            programs,
            desktop,
            others,
            icons,
            remarks,
            clipboard: String::new(),
            is_closing: false,
            is_closed: false,
            pace: None,
        };
        window.settle();
        window
    }

    /// Ends the program and starts it again.
    pub fn restart(mut self) -> Self {
        self.app().end();
        drop(self.harness);
        Self::open(self.folder, self.secrets)
    }

    /// The same, but with other folders or archives.
    pub fn restart_with(mut self, sides: [&str; 2]) -> Self {
        self.app().end();
        drop(self.harness);
        Self::open_as(self.folder, self.secrets, &sides, None)
    }

    /// The same, but it shows the folders of the last time.
    pub fn restart_as_it_was(mut self) -> Self {
        self.app().end();
        drop(self.harness);
        Self::open_as(self.folder, self.secrets, &[], None)
    }

    pub fn app(&mut self) -> &mut App {
        self.harness.state_mut().as_mut().unwrap()
    }

    pub fn path(&self, name: &str) -> PathBuf {
        // The way that the program shows it.
        self.folder
            .path()
            .join(name.replace('/', std::path::MAIN_SEPARATOR_STR))
    }

    pub fn read(&self, name: &str) -> String {
        let text = fs::read_to_string(self.path(name));
        text.unwrap_or_else(|error| panic!("{name}: {error}\n{}", self.text()))
    }

    pub fn resize(&mut self, size: [f32; 2]) {
        self.harness.set_size(size.into());
        self.settle();
    }

    /// Lets time pass, in steps of a tenth of a second.
    pub fn pass(&mut self, seconds: f64) {
        let usual = self.pace.replace(0.1);
        for _ in 0..(seconds * 10.0).round() as usize {
            self.step();
        }
        self.pace = usual;
    }

    pub fn step(&mut self) {
        self.harness.input_mut().time = self
            .pace
            .map(|pace| self.harness.ctx.input(|input| input.time) + pace);
        self.harness.step();
        // What the library for windows does with the clipboard.
        let output = self.harness.output();
        for command in &output.platform_output.commands {
            if let egui::OutputCommand::CopyText(text) = command {
                self.clipboard.clone_from(text);
            }
        }
        let wants = |wish: ViewportCommand| {
            let mut windows = output.viewport_output.values();
            windows.any(|window| window.commands.contains(&wish))
        };
        let is_closed = self.is_closing && !wants(ViewportCommand::CancelClose);
        self.is_closed |= is_closed;
        self.is_closing = false;
        let is_shown = wants(ViewportCommand::Minimized(false));
        let is_paste = wants(ViewportCommand::RequestPaste);
        if wants(ViewportCommand::Close) {
            self.want_to_close();
        }
        if is_shown {
            self.minimize(false);
        }
        if is_paste && !self.clipboard.is_empty() {
            let event = egui::Event::Paste(self.clipboard.clone());
            self.harness.input_mut().events.push(event);
        }
    }

    fn viewport(&mut self) -> &mut egui::ViewportInfo {
        let input = self.harness.input_mut();
        input.viewports.entry(input.viewport_id).or_default()
    }

    pub fn minimize(&mut self, is_minimized: bool) {
        self.viewport().minimized = Some(is_minimized);
    }

    fn want_to_close(&mut self) {
        self.viewport().events.push(egui::ViewportEvent::Close);
        self.is_closing = true;
    }

    /// Closes the window with its own button.
    pub fn close(&mut self) {
        self.want_to_close();
        // A question gets its place after some frames.
        for _ in 0..3 {
            self.step();
        }
    }

    /// Draws until the condition is met.
    pub fn wait(&mut self, what: &str, mut condition: impl FnMut(&mut Self) -> bool) {
        let start = Instant::now();
        loop {
            while !condition(self) {
                assert!(
                    // Computers that do much else can stop for some seconds.
                    start.elapsed() < Duration::from_secs(30),
                    "waited too long for: {what}\n{}",
                    self.text()
                );
                self.step();
                std::thread::sleep(Duration::from_millis(3));
            }
            // New dialogs are invisible at first, until their size is known.
            for _ in 0..3 {
                self.step();
            }
            // What was there may have been the last picture of an old dialog.
            if condition(self) {
                return;
            }
        }
    }

    /// Draws until everything that was started has ended.
    pub fn settle(&mut self) {
        for _ in 0..3 {
            self.step();
        }
        self.wait("work to end", |window| window.app().is_idle());
        for _ in 0..3 {
            self.step();
        }
    }

    pub fn press(&mut self, key: Key) {
        self.press_with(Modifiers::NONE, key);
    }

    pub fn press_with(&mut self, modifiers: Modifiers, key: Key) {
        self.harness.key_press_modifiers(modifiers, key);
        self.settle();
    }

    /// Something that keys do in the end, while others are held.
    pub fn event_with(&mut self, modifiers: Modifiers, event: egui::Event) {
        self.harness.event_modifiers(event, modifiers);
        self.settle();
    }

    /// The same without waiting, for when a question will come up.
    pub fn harness_press(&mut self, key: Key) {
        self.harness.key_press(key);
        self.step();
    }

    /// Replaces what is in a field and confirms it with Enter, without waiting.
    pub fn harness_fill(&mut self, label: &str, text: &str) {
        let field = self.harness.get_by_role_and_label(Role::TextInput, label);
        field.click();
        self.step();
        self.harness.key_press_modifiers(CTRL, Key::A);
        self.step();
        self.harness.event(egui::Event::Text(text.into()));
        self.step();
        self.harness_press(Key::Enter);
    }

    /// Presses a key for the next step.
    pub fn queue(&mut self, key: Key) {
        self.harness.key_press(key);
    }

    /// The same for something that is typed.
    pub fn queue_with(&mut self, modifiers: Modifiers, key: Key) {
        self.harness.key_press_modifiers(modifiers, key);
    }

    pub fn queue_text(&mut self, text: &str) {
        self.harness.event(egui::Event::Text(text.to_owned()));
    }

    pub fn harness_click(&mut self, label: &str) {
        self.harness.get_by_label(label).click();
        self.step();
    }

    pub fn harness_answer(&mut self, label: &str) {
        self.button(label).click();
        self.step();
    }

    /// What is left of Ctrl+V after the library for windows has seen it.
    pub fn release_v(&mut self) {
        self.queue_release_of_v();
        self.settle();
    }

    /// The same for the next step.
    pub fn queue_release_of_v(&mut self) {
        self.harness.event(egui::Event::Key {
            key: Key::V,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: CTRL,
        });
    }

    pub fn drag(&mut self, from: &str, to: &str) {
        let end = self.harness.get_by_label(to).rect().center();
        self.hold(from, end, 0);
        self.drop_at(end);
    }

    pub fn drag_at(&mut self, from: egui::Pos2, to: egui::Pos2) {
        self.hold_at(from, to, 0);
        self.drop_at(to);
    }

    pub fn event(&mut self, event: egui::Event) {
        self.harness.event(event);
        self.settle();
    }

    pub fn type_text(&mut self, text: &str) {
        self.event(egui::Event::Text(text.into()));
    }

    /// Clicks something, found by what it is called.
    pub fn click(&mut self, label: &str) {
        self.harness.get_by_label(label).click();
        self.settle();
    }

    /// Runs a command from the menu of the program.
    pub fn choose(&mut self, menu: &str, command: &str) {
        self.click("Menu");
        self.click_menu(menu);
        self.click_menu(command);
    }

    pub fn double_click(&mut self, label: &str) {
        self.double_click_at(self.place_of(label).center());
    }

    pub fn double_click_at(&mut self, place: egui::Pos2) {
        self.clicks_at(Modifiers::NONE, place, 2);
    }

    /// Clicks somewhere on the screen so often.
    pub fn clicks_at(&mut self, modifiers: Modifiers, place: egui::Pos2, count: usize) {
        self.harness.hover_at(place);
        self.step();
        // All at once, because every step takes a quarter of a second.
        let button = |pressed| egui::Event::PointerButton {
            pos: place,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        };
        self.harness.input_mut().modifiers = modifiers;
        let events = [true, false].repeat(count).into_iter().map(button);
        self.harness.input_mut().events.extend(events);
        self.settle();
        self.harness.input_mut().modifiers = Modifiers::NONE;
    }

    /// The same for a name that appears more than once.
    pub fn click_first(&mut self, label: &str) {
        self.harness
            .query_all_by_label(label)
            .next()
            .unwrap()
            .click();
        self.settle();
    }

    pub fn click_last(&mut self, label: &str) {
        let node = self.harness.query_all_by_label(label).last().unwrap();
        node.click();
        self.settle();
    }

    /// Clicks an entry of a menu, whose text also has an icon and keys.
    pub fn click_menu(&mut self, label: &str) {
        use egui_kittest::kittest::NodeT;
        let label = format!(" {label}");
        // “Copy” is also part of “Copy names”.
        let nodes = self.harness.query_all_by_label_contains(&label);
        let length = |node: &egui_kittest::Node<'_>| {
            let text = node.accesskit_node().label();
            text.map_or(0, |text| text.chars().count())
        };
        let Some(node) = nodes.min_by_key(length) else {
            panic!("{label:?} is not in the menu: {}", self.text());
        };
        node.click();
        self.settle();
    }

    /// Clicks into a field for text.
    pub fn click_field(&mut self, label: &str) {
        self.harness
            .get_by_role_and_label(Role::TextInput, label)
            .click();
        self.settle();
    }

    /// Opens the menu of a field for text, where it begins.
    pub fn right_click_field(&mut self, label: &str) {
        let field = self.harness.get_by_role_and_label(Role::TextInput, label);
        let place = field.rect().left_center() + egui::vec2(12.0, 0.0);
        self.right_click_at(place);
    }

    /// What is written in a field.
    pub fn field(&self, label: &str) -> String {
        use egui_kittest::kittest::NodeT;
        let field = self.harness.get_by_role_and_label(Role::TextInput, label);
        field.accesskit_node().value().unwrap_or_default()
    }

    /// What was chosen in a list.
    pub fn chosen(&self, label: &str) -> String {
        use egui_kittest::kittest::NodeT;
        let list = self.harness.get_by_role_and_label(Role::ComboBox, label);
        list.accesskit_node().value().unwrap_or_default()
    }

    pub fn place_of_field(&self, label: &str) -> egui::Rect {
        let field = self.harness.get_by_role_and_label(Role::TextInput, label);
        field.rect()
    }

    /// Where the text of the editor is, and what is in it.
    pub fn long_field(&self) -> (egui::Rect, String) {
        use egui_kittest::kittest::NodeT;
        let field = self.harness.get_by_role(Role::MultilineTextInput);
        let text = field.accesskit_node().value().unwrap_or_default();
        (field.rect(), text)
    }

    pub fn place_of_number(&self, label: &str) -> egui::Rect {
        let field = self.harness.get_by_role_and_label(Role::SpinButton, label);
        field.rect()
    }

    /// Whether an entry of the open menu can be chosen.
    pub fn is_offered(&self, label: &str) -> bool {
        use egui_kittest::kittest::NodeT;
        let label = format!(" {label}");
        let mut nodes = self.harness.query_all_by_label_contains(&label);
        let node = nodes.next().expect("it is in the menu");
        !node.accesskit_node().is_disabled()
    }

    /// The entries of an open menu with their keys, and whether they can be chosen.
    pub fn menu_entries(&self) -> Vec<(String, bool)> {
        use egui_kittest::kittest::NodeT;
        let all = self.harness.query_all_by_role(Role::Button);
        let entries = all.filter_map(|node| {
            let node = node.accesskit_node();
            let label = node.label()?;
            // They begin with an icon.
            let (icon, title) = label.split_once(' ')?;
            let is_icon = icon.chars().all(|c| ('\u{E000}'..='\u{F8FF}').contains(&c));
            is_icon.then(|| (title.trim().to_owned(), !node.is_disabled()))
        });
        entries.collect()
    }

    /// Opens a list to choose from.
    pub fn click_combo(&mut self, label: &str) {
        self.harness
            .get_by_role_and_label(Role::ComboBox, label)
            .click();
        self.settle();
    }

    /// Clicks into a field for a number.
    pub fn click_number(&mut self, label: &str) {
        self.harness
            .get_by_role_and_label(Role::SpinButton, label)
            .click();
        self.settle();
    }

    /// The same for the box to check in front of a field.
    pub fn click_check_box(&mut self, label: &str) {
        self.harness
            .get_by_role_and_label(Role::CheckBox, label)
            .click();
        self.settle();
    }

    /// Clicks while keys such as Shift are held.
    pub fn click_with(&mut self, modifiers: Modifiers, label: &str) {
        self.harness.get_by_label(label).click_modifiers(modifiers);
        self.settle();
    }

    /// What the mouse looks like.
    pub fn mouse(&self) -> egui::CursorIcon {
        self.harness.output().platform_output.cursor_icon
    }

    /// Clicks somewhere on the screen.
    pub fn click_at(&mut self, at: egui::Pos2) {
        self.click_with_button(egui::PointerButton::Primary, at);
    }

    pub fn right_click_at(&mut self, at: egui::Pos2) {
        self.click_with_button(egui::PointerButton::Secondary, at);
    }

    fn click_with_button(&mut self, button: egui::PointerButton, at: egui::Pos2) {
        self.harness.hover_at(at);
        self.step();
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let events = [true, false].map(button);
        self.harness.input_mut().events.extend(events);
        self.settle();
    }

    /// Turns the wheel over something. Positive distances lead to the end.
    pub fn scroll(&mut self, label: &str, distance: f32) {
        self.scroll_with(Modifiers::NONE, label, distance);
    }

    pub fn scroll_with(&mut self, modifiers: Modifiers, label: &str, distance: f32) {
        let place = self.harness.get_by_label(label).rect().center();
        self.wheel(modifiers, place, distance);
    }

    pub fn scroll_at(&mut self, place: egui::Pos2, distance: f32) {
        self.wheel(Modifiers::NONE, place, distance);
    }

    fn wheel(&mut self, modifiers: Modifiers, place: egui::Pos2, distance: f32) {
        self.harness.hover_at(place);
        self.turn_wheel(modifiers, distance);
        self.settle();
    }

    /// Turns the wheel where the mouse is, and does not wait for what happens then.
    pub fn turn_wheel(&mut self, modifiers: Modifiers, distance: f32) {
        self.harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -distance),
            phase: egui::TouchPhase::Move,
            modifiers,
        });
        self.step();
    }

    /// Drags something somewhere and keeps it there for some frames.
    pub fn hold(&mut self, from: &str, at: egui::Pos2, frames: usize) {
        self.hold_at(self.place_of(from).center(), at, frames);
    }

    pub fn hold_at(&mut self, start: egui::Pos2, at: egui::Pos2, frames: usize) {
        self.harness.drag_at(start);
        self.step();
        for part in [0.3, 0.6, 1.0] {
            self.harness.hover_at(start + (at - start) * part);
            self.step();
        }
        for _ in 0..frames {
            self.step();
        }
    }

    /// The same with the other button, for a moment.
    pub fn right_drag_at(&mut self, from: egui::Pos2, to: egui::Pos2) {
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.harness.hover_at(from);
        self.step();
        self.harness.event(button(from, true));
        for part in [0.3, 0.6, 1.0] {
            self.step();
            self.harness.hover_at(from + (to - from) * part);
        }
        self.step();
        self.harness.event(button(to, false));
        self.settle();
    }

    /// Lets go of what was dragged.
    pub fn drop_at(&mut self, at: egui::Pos2) {
        self.harness.hover_at(at);
        self.step();
        self.harness.drop_at(at);
        self.settle();
    }

    /// Another window comes to the front, or this one again.
    pub fn focus(&mut self, is_in_front: bool) {
        self.harness.input_mut().focused = is_in_front;
        self.harness.event(egui::Event::WindowFocused(is_in_front));
        self.step();
    }

    pub fn hover(&mut self, at: egui::Pos2) {
        self.harness.hover_at(at);
        self.step();
    }

    /// Files that another program drops.
    pub fn drop_from_outside(&mut self, names: &[&str]) {
        let files = names.iter().map(|name| egui::DroppedFile {
            path: Some(self.path(name)),
            ..Default::default()
        });
        let files: Vec<_> = files.collect();
        self.harness.input_mut().dropped_files = files;
        self.settle();
    }

    /// Files that another program drags to some place. For the program, no button is down.
    pub fn drag_from_outside(&mut self, way: Way, names: &[&str], at: egui::Pos2) {
        match way {
            Way::Library => {
                let files = names.iter().map(|name| egui::HoveredFile {
                    path: Some(self.path(name)),
                    ..Default::default()
                });
                self.harness.input_mut().hovered_files = files.collect();
                *self.others.mouse.lock().unwrap() = Some(at);
            }
            Way::System => Dragging::hover(&self.harness.ctx, at.into()),
        }
        self.pass(0.1);
    }

    /// It drops them there.
    pub fn drop_from_outside_at(&mut self, way: Way, names: &[&str], at: egui::Pos2) {
        self.drag_from_outside(way, names, at);
        match way {
            Way::Library => {
                self.harness.input_mut().hovered_files.clear();
                self.drop_from_outside(names);
                *self.others.mouse.lock().unwrap() = None;
            }
            Way::System => {
                let files = names.iter().map(|name| self.path(name)).collect();
                Dragging::receive(&self.harness.ctx, files, Some(at.into()));
                self.settle();
            }
        }
    }

    /// It drags them out of the window.
    pub fn leave_from_outside(&mut self, way: Way) {
        match way {
            Way::Library => self.harness.input_mut().hovered_files.clear(),
            Way::System => Dragging::leave(&self.harness.ctx),
        }
        self.settle();
    }

    /// Where something is on the screen.
    pub fn place_of(&self, label: &str) -> egui::Rect {
        self.harness.get_by_label(label).rect()
    }

    /// The same for something that is in both panes, from the left to the right.
    pub fn places_of(&self, label: &str) -> Vec<egui::Rect> {
        let nodes = self.harness.query_all_by_label(label);
        let mut places: Vec<_> = nodes.map(|node| node.rect()).collect();
        places.sort_by(|a, b| a.left().total_cmp(&b.left()));
        places
    }

    /// The same for labels that begin or end with something else, such as those in menus.
    pub fn places_with(&self, part: &str) -> Vec<egui::Rect> {
        let nodes = self.harness.query_all_by_label_contains(part);
        nodes.map(|node| node.rect()).collect()
    }

    pub fn right_click_last(&mut self, label: &str) {
        let node = self.harness.query_all_by_label(label).last().unwrap();
        node.click_secondary();
        self.settle();
    }

    /// Clicks a button of a dialog, whose name may also be somewhere below it.
    pub fn answer(&mut self, label: &str) {
        self.button(label).click();
        self.settle();
    }

    fn button<'a>(&'a self, label: &'a str) -> egui_kittest::Node<'a> {
        let buttons = self.harness.get_all_by_role_and_label(Role::Button, label);
        buttons.last().unwrap()
    }

    /// Where a button is. It is that of a dialog if there are others.
    pub fn place_of_button(&self, label: &str) -> egui::Rect {
        self.button(label).rect()
    }

    /// What has the keyboard, as far as it has a name.
    pub fn focused(&self) -> Option<String> {
        use egui_kittest::kittest::NodeT;
        let all = self.harness.query_all_by(|node| node.is_focused());
        all.last().and_then(|node| node.accesskit_node().label())
    }

    pub fn has(&self, label: &str) -> bool {
        self.harness.query_all_by_label(label).next().is_some()
    }

    /// Whether a box has a mark.
    pub fn is_checked(&self, label: &str) -> bool {
        use egui_kittest::kittest::NodeT;
        let node = self.harness.get_by_label(label);
        node.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
    }

    /// Whether a button can be used.
    pub fn is_enabled(&self, label: &str) -> bool {
        use egui_kittest::kittest::NodeT;
        let node = self.harness.get_by_label(label);
        !node.accesskit_node().is_disabled()
    }

    /// Everything that can be read in the window, for messages of tests.
    pub fn text(&self) -> String {
        fn collect(node: &egui_kittest::Node<'_>, depth: usize, result: &mut String) {
            use egui_kittest::kittest::NodeT;
            let access = node.accesskit_node();
            let words: Vec<_> = access.label().into_iter().chain(access.value()).collect();
            if !words.is_empty() {
                let (role, words) = (access.role(), words.join(": "));
                result.push_str(&format!("{:depth$}{role:?} {words}\n", ""));
            }
            for child in node.children() {
                collect(&child, depth + 1, result);
            }
        }
        let mut result = String::new();
        collect(&self.harness.root(), 0, &mut result);
        result
    }

    /// What is in the way of something else, or beyond the sides of the window. Rows of lists have
    /// buttons and do not count. This only makes sense while no dialog is open.
    pub fn collisions(&self) -> Vec<String> {
        use egui_kittest::kittest::NodeT;
        let whole = self.harness.ctx.content_rect().expand(0.5);
        let mut lists: Vec<egui::Rect> = Vec::new();
        let mut parts: Vec<(String, egui::Rect)> = Vec::new();
        for node in self.harness.query_all_by(|_| true) {
            let is_leaf = node.children().next().is_none();
            let access = node.accesskit_node();
            let name = access.label().unwrap_or_default();
            if name.is_empty() {
                // Such nodes do not always have a place.
                continue;
            }
            let area = node.rect();
            if access.role() == Role::Unknown {
                lists.push(area);
            } else if is_leaf {
                parts.push((name, area));
            }
        }
        parts.retain(|(_, area)| !lists.iter().any(|list| list.contains(area.center())));
        let mut found = Vec::new();
        for (index, (name, area)) in parts.iter().enumerate() {
            if area.left() < whole.left() || area.right() > whole.right() {
                found.push(format!("{name} is outside: {area:?}"));
            }
            for (other, place) in &parts[..index] {
                if area.shrink(0.5).intersects(place.shrink(0.5)) {
                    found.push(format!("{name} is over {other}"));
                }
            }
        }
        found
    }

    /// Names of the items in a pane as they are shown.
    pub fn names(&mut self, side: usize) -> Vec<String> {
        let tab = self.app().panes[side].tab();
        tab.shown().map(|entry| entry.name.clone()).collect()
    }

    /// Name of the item under the cursor of the active pane.
    pub fn cursor(&mut self) -> String {
        let app = self.app();
        let entry = app.panes[app.active].tab().current();
        entry.map_or("..".into(), |entry| entry.name.clone())
    }

    /// Puts the cursor on an item of the active pane. In lists with items from
    /// many folders, the name needs the folder in front of it.
    pub fn select(&mut self, key: &str) {
        let app = self.app();
        let active = app.active;
        let tab = app.panes[active].tab_mut();
        tab.select(key);
        assert!(tab.current().is_some_and(|item| item.has_key(key)), "{key}");
        self.settle();
    }

    pub fn palette(&self) -> &'static Palette {
        Palette::of(self.harness.ctx.theme())
    }

    pub fn zoom_factor(&self) -> f32 {
        self.harness.ctx.zoom_factor()
    }

    /// The fonts of a family, in the order in which characters are looked for.
    pub fn fonts(&self, family: &egui::FontFamily) -> Vec<String> {
        let context = &self.harness.ctx;
        context.fonts(|fonts| fonts.definitions().families[family].clone())
    }

    /// The colour that a word is drawn with.
    pub fn color_of(&self, word: &str) -> Option<egui::Color32> {
        let output = self.harness.output();
        output.shapes.iter().find_map(|shape| {
            let egui::Shape::Text(text) = &shape.shape else {
                return None;
            };
            text.galley.rows.iter().find_map(|row| {
                let text = row.text();
                let at = text[..text.find(word)?].chars().count();
                let vertex = row.glyphs[at].first_vertex as usize;
                Some(row.visuals.mesh.vertices[vertex].color)
            })
        })
    }

    /// Where a text is that is only drawn, without a name for others.
    #[track_caller]
    pub fn place_of_drawn(&self, text: &str) -> egui::Rect {
        self.find_drawn(text).expect("it is drawn")
    }

    pub fn is_drawn(&self, text: &str) -> bool {
        self.find_drawn(text).is_some()
    }

    fn find_drawn(&self, text: &str) -> Option<egui::Rect> {
        let output = self.harness.output();
        output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(shape) if shape.galley.text() == text => {
                Some(shape.galley.rect.translate(shape.pos.to_vec2()))
            }
            _ => None,
        })
    }

    /// All texts that are drawn, and where.
    pub fn drawn(&self) -> Vec<(String, egui::Rect)> {
        let shapes = &self.harness.output().shapes;
        let texts = shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => {
                let place = text.galley.rect.translate(text.pos.to_vec2());
                Some((text.galley.text().to_owned(), place))
            }
            _ => None,
        });
        texts.collect()
    }

    /// The hints that appear when the mouse rests somewhere, and where they are.
    pub fn hints(&mut self, at: egui::Pos2) -> Vec<(String, egui::Rect)> {
        self.hover(egui::pos2(1.0, 1.0));
        self.settle();
        let before = self.drawn();
        self.hover(at);
        // They take a moment.
        for _ in 0..60 {
            self.step();
        }
        let mut hints = self.drawn();
        hints.retain(|text| !before.contains(text));
        hints
    }

    /// Whether a text at this place is in sight, and not scrolled away.
    pub fn is_drawn_at(&self, text: &str, place: egui::Rect) -> bool {
        self.harness.output().shapes.iter().any(|shape| {
            let egui::Shape::Text(drawn) = &shape.shape else {
                return false;
            };
            let area = drawn.galley.rect.translate(drawn.pos.to_vec2());
            drawn.galley.text().contains(text)
                && place.contains(area.center())
                && shape.clip_rect.contains(place.center())
        })
    }

    /// The handles of all scroll bars.
    pub fn bars(&self) -> Vec<egui::Rect> {
        let colors = [false, true].map(|is_held| theme::bar_color(self.palette(), is_held));
        let shapes = &self.harness.output().shapes;
        let bars = shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::Rect(bar) if colors.contains(&bar.fill) => Some(bar.rect),
            _ => None,
        });
        bars.collect()
    }

    pub fn screen(&self) -> egui::Rect {
        self.harness.ctx.content_rect()
    }

    /// Where a row of a long text is, unless it is out of sight.
    pub fn place_of_row(&self, row: &str) -> Option<egui::Rect> {
        let output = self.harness.output();
        output.shapes.iter().find_map(|shape| {
            let egui::Shape::Text(text) = &shape.shape else {
                return None;
            };
            let mut rows = text.galley.rows.iter();
            let row = rows.find(|part| part.text() == row)?;
            let place = row.rect().translate(text.pos.to_vec2());
            shape.clip_rect.contains(place.center()).then_some(place)
        })
    }

    /// The size of the picture of a line of text. It is larger if something is selected.
    pub fn vertices_of(&self, line: &str) -> usize {
        let output = self.harness.output();
        let texts = output.shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(&text.galley),
            _ => None,
        });
        let mut rows = texts.flat_map(|galley| &galley.rows);
        let row = rows.find(|row| row.text() == line);
        row.map_or(0, |row| row.visuals.mesh.vertices.len())
    }

    /// Saves a picture if a folder for them is given. Whoever wants to read Chinese there
    /// names the file of a font in `FERRO_PICTURE_FONT`.
    pub fn picture(&mut self, name: &str) {
        if let Some(folder) = std::env::var_os("FERRO_PICTURES") {
            if let Some(font) = std::env::var_os("FERRO_PICTURE_FONT") {
                let context = &self.harness.ctx;
                let mut fonts = context.fonts(|fonts| fonts.definitions().clone());
                let data = egui::FontData::from_owned(fs::read(font).unwrap());
                fonts.font_data.insert("pictures".into(), data.into());
                for family in fonts.families.values_mut() {
                    family.push("pictures".into());
                }
                context.set_fonts(fonts);
                self.harness.step();
                self.harness.step();
            }
            self.save_picture(&Path::new(&folder).join(format!("{name}.png")));
        }
    }

    pub fn save_picture(&mut self, path: &Path) {
        let image = self.pixels();
        // The harness leaves a margin around everything.
        let edge = (8.0 * self.harness.ctx.pixels_per_point()) as u32;
        let (width, height) = (image.width() - 2 * edge, image.height() - 2 * edge);
        let image = image::imageops::crop_imm(&image, edge, edge, width, height);
        image.to_image().save(path).unwrap();
    }

    /// What is on the screen, where [`Self::place_of`] says.
    pub fn pixels(&mut self) -> image::RgbaImage {
        self.harness.render().unwrap()
    }

    /// Where an icon of the stand-in is in an area, as far as it can be seen.
    pub fn icon_in(&mut self, icon: &str, area: egui::Rect) -> Option<egui::Rect> {
        let image = self.pixels();
        let color = FakeIcons::color(icon).to_array();
        let mut found = egui::Rect::NOTHING;
        for (x, y, pixel) in image.enumerate_pixels() {
            let place = egui::pos2(x as f32, y as f32);
            if pixel.0 == color && area.contains(place) {
                let pixel = egui::Rect::from_min_size(place, egui::Vec2::splat(1.0));
                found = found.union(pixel);
            }
        }
        found.is_positive().then_some(found)
    }
}
