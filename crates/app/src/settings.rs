//! What the program remembers between runs.

use crate::{
    favorites::Favorite,
    fonts,
    i18n::Language,
    keys,
    orders::{self, Order},
    toolbar::{self, Item},
    viewable,
    visits::Visit,
};
use ferro_core::{jobs::CopyOptions, pattern::Pattern, rename::Rule};
use ferro_plugin::{Field, FieldKind, FileType, Text};
use ferro_temporary::Choice;
use ferro_vfs::{Entry, VPath};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeMap,
    fmt::Write,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

/// Which icons files have in lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileIcons {
    /// Those of this program
    #[default]
    Own,
    System,
}

impl From<Theme> for egui::ThemePreference {
    fn from(theme: Theme) -> Self {
        match theme {
            Theme::System => Self::System,
            Theme::Light => Self::Light,
            Theme::Dark => Self::Dark,
        }
    }
}

/// How a tab shows its folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum View {
    /// One item per row, with size and time.
    #[default]
    Details,
    /// Names only, in several columns.
    Brief,
    /// Pictures with their names.
    Thumbnails,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThumbnailSize {
    Small,
    #[default]
    Medium,
    Large,
    Huge,
}

impl ThumbnailSize {
    pub const ALL: [Self; 4] = [Self::Small, Self::Medium, Self::Large, Self::Huge];

    pub fn points(self) -> f32 {
        match self {
            Self::Small => 64.0,
            Self::Medium => 112.0,
            Self::Large => 176.0,
            Self::Huge => 256.0,
        }
    }

    /// The next larger or smaller size, or the same if there is none.
    pub fn step(self, larger: bool) -> Self {
        let index = self as usize;
        let to = if larger {
            index + 1
        } else {
            index.saturating_sub(1)
        };
        Self::ALL[to.min(Self::ALL.len() - 1)]
    }
}

/// Where the main button of a dialog is among the others, such as "OK" next to "Cancel".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MainButton {
    Left,
    #[default]
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProxyKind {
    #[default]
    None,
    Http,
    Socks5,
}

/// The server that connections go through.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Proxy {
    pub kind: ProxyKind,
    pub host: String,
    /// `None` for the usual one.
    pub port: Option<u16>,
    /// Empty if the server lets everybody pass.
    pub user: String,
    /// Whether the system keeps a password.
    pub has_password: bool,
}

impl Proxy {
    pub fn is_on(&self) -> bool {
        self.kind != ProxyKind::None && !self.host.trim().is_empty()
    }

    pub fn usual_port(&self) -> u16 {
        match self.kind {
            ProxyKind::Socks5 => 1080,
            _ => 8080,
        }
    }

    /// The address for plugins, see [`ferro_plugin::keys::PROXY`].
    pub fn address(&self, password: &str) -> String {
        let scheme = match self.kind {
            ProxyKind::Socks5 => "socks5h",
            _ => "http",
        };
        // Whole addresses may have been pasted.
        let host = self.host.trim().trim_end_matches('/');
        let host = host.split_once("://").map_or(host, |(_, host)| host);
        let (host, port) = match host.rsplit_once(':') {
            Some((name, port)) if !name.contains(':') || name.ends_with(']') => (name, Some(port)),
            _ => (host, None),
        };
        let port = self.port.or(port.and_then(|port| port.parse().ok()));
        let port = port.unwrap_or(self.usual_port());
        let host = match host.contains(':') && !host.starts_with('[') {
            true => format!("[{host}]"),
            false => host.to_owned(),
        };
        let login = match self.user.trim() {
            "" => String::new(),
            user => format!("{}:{}@", escape(user), escape(password)),
        };
        format!("{scheme}://{login}{host}:{port}")
    }
}

fn escape(text: &str) -> String {
    let mut escaped = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            escaped.push(byte.into());
        } else {
            let _ = write!(escaped, "%{byte:02X}");
        }
    }
    escaped
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub language: Language,
    pub theme: Theme,
    pub main_button: MainButton,
    pub file_icons: FileIcons,
    pub zoom: f32,
    /// For the contents of files. It does not depend on the other one.
    pub text_zoom: f32,
    /// `None` is ours.
    pub interface_font: Option<fonts::Choice>,
    /// For the contents of files.
    pub text_font: Option<fonts::Choice>,
    pub show_hidden: bool,
    pub compact: bool,
    /// Tells all that is known about a file when the mouse rests on it.
    pub file_hints: bool,
    /// Also what the system says, which has to open the file for that.
    pub system_hints: bool,
    /// Whether a click on the name of the chosen item changes the name.
    pub rename_with_click: bool,
    /// How lists are sorted until the user changes it.
    #[serde(deserialize_with = "orders::read_if_known")]
    pub usual_order: Order,
    /// Whether the window and its tabs come back when the program starts again.
    pub keep_window: bool,
    /// Whether each folder keeps the order that the user chose for it.
    pub keep_orders: bool,
    /// Whether there is a bar above the panes.
    pub toolbar: bool,
    /// What is in it. `None` as long as the user has not changed it, so that new
    /// versions can.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub toolbar_items: Option<Vec<Item>>,
    pub sidebar: bool,
    pub function_keys: bool,
    #[serde(skip_serializing_if = "keys::Changes::is_empty")]
    pub keys: keys::Changes,
    /// Jobs that run at the same time.
    pub parallel_jobs: usize,
    /// Asks how to overwrite files with more than `large_file` megabytes.
    pub ask_for_large_files: bool,
    pub large_file: u64,
    /// Reads every copy again to compare it with the original.
    pub verify_copies: bool,
    /// Where temporary files are. Empty for the usual folder.
    pub temporary_folder: String,
    pub limit_temporary: bool,
    /// The most that temporary files can take, in megabytes.
    pub temporary_limit: u64,
    /// Asks before archives with more than `large_copy` megabytes are copied to this
    /// computer in order to open them.
    pub ask_before_copying: bool,
    pub large_copy: u64,
    pub thumbnail_size: ThumbnailSize,
    /// Megabytes of thumbnails to keep on the disk.
    pub thumbnail_cache: u64,
    /// Files have to be fetched for that.
    pub server_thumbnails: bool,
    /// Command lines of programs to look at files and to change them. Empty for
    /// what this program can do itself.
    pub viewer: String,
    /// Whether files open there if it can show them.
    pub open_in_viewer: bool,
    /// Patterns for files that open with the usual program nevertheless.
    pub viewer_exceptions: String,
    pub editor: String,
    pub comparer: String,
    /// Command line of the terminal program. Empty for the usual one.
    pub terminal: String,
    pub proxy: Proxy,
    /// Whether players get the address of a film on a server, and no copy. Needs a service at
    /// which they can ask for it.
    pub play_from_servers: bool,
    /// What new archives are like.
    #[serde(skip_serializing_if = "Packing::is_usual")]
    pub packing: Packing,
    /// Rules for renaming many files that were saved, in the order of their names.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub renaming: Vec<Renaming>,
    /// The rule that was used last, if it was not the usual one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_renaming: Option<Rule>,
    /// Whether both sides are next to each other when folders are synchronised.
    pub sync_sides: bool,
    /// Plugins that are turned off, by the short names of their files, with the names
    /// they had.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub plugins_off: BTreeMap<String, Text>,
    pub favorites: Vec<Favorite>,
    /// Whether to write down where the user has been.
    pub keep_history: bool,
    pub window: Window,
}

/// A rule for renaming many files with a name from the user.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Renaming {
    pub name: String,
    pub rule: Rule,
}

/// What was chosen for the last new archive.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Packing {
    /// The [`FileType::id`]. Empty for the first one that there is.
    pub file_type: String,
    /// The fields of all types that were used so far.
    pub values: BTreeMap<String, String>,
}

impl Packing {
    fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    /// The value for a field, which is something that can be chosen.
    pub fn value(&mut self, field: &Field) -> &mut String {
        let value = self.values.entry(field.key.clone());
        let value = value.or_insert_with(|| field.default.clone());
        if let FieldKind::Choice { options } = &field.kind
            && !options.iter().any(|option| option.value == *value)
        {
            value.clone_from(&field.default);
        }
        value
    }

    /// The values that a type needs.
    pub fn values_for(&mut self, file_type: &FileType) -> BTreeMap<String, String> {
        let fields = file_type.create_fields.iter();
        fields
            .map(|field| (field.key.clone(), self.value(field).clone()))
            .collect()
    }

    /// Forgets what has to stay secret.
    pub fn without_secrets(mut self, file_type: &FileType) -> Self {
        for field in &file_type.create_fields {
            if field.kind == FieldKind::Password {
                self.values.remove(&field.key);
            }
        }
        self
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: Language::Auto,
            theme: Theme::System,
            main_button: MainButton::Right,
            file_icons: FileIcons::Own,
            zoom: 1.0,
            text_zoom: 1.0,
            interface_font: None,
            text_font: None,
            show_hidden: false,
            compact: false,
            file_hints: true,
            system_hints: true,
            rename_with_click: true,
            usual_order: Order::default(),
            keep_window: true,
            keep_orders: true,
            toolbar: true,
            toolbar_items: None,
            sidebar: true,
            function_keys: true,
            keys: keys::Changes::new(),
            parallel_jobs: 2,
            ask_for_large_files: true,
            large_file: 100,
            verify_copies: false,
            temporary_folder: String::new(),
            limit_temporary: false,
            temporary_limit: 10_000,
            ask_before_copying: true,
            large_copy: 100,
            thumbnail_size: ThumbnailSize::default(),
            thumbnail_cache: 200,
            server_thumbnails: false,
            viewer: String::new(),
            open_in_viewer: false,
            viewer_exceptions: viewable::EXCEPTIONS.to_owned(),
            editor: String::new(),
            comparer: String::new(),
            terminal: String::new(),
            proxy: Proxy::default(),
            play_from_servers: false,
            packing: Packing::default(),
            plugins_off: BTreeMap::new(),
            renaming: Vec::new(),
            last_renaming: None,
            sync_sides: false,
            favorites: Vec::new(),
            keep_history: true,
            window: Window::default(),
        }
    }
}

impl Settings {
    /// How the window looks at the start.
    pub fn last_window(&self) -> Window {
        if self.keep_window {
            return self.window.clone();
        }
        Window {
            split: self.window.split,
            ..Window::default()
        }
    }

    pub fn copying(&self) -> CopyOptions {
        CopyOptions {
            ask_above: self
                .ask_for_large_files
                .then(|| self.large_file.saturating_mul(1 << 20)),
            verify: self.verify_copies,
            follow_links: false,
            overwrite: false,
        }
    }

    /// Where temporary files are, and how large they can become.
    pub fn temporary(&self) -> Choice {
        let folder = self.temporary_folder.trim();
        Choice {
            folder: (!folder.is_empty()).then(|| folder.into()),
            limit: self
                .limit_temporary
                .then(|| self.temporary_limit.saturating_mul(1 << 20)),
        }
    }

    /// Whether a file opens in the viewer instead of the usual program.
    pub fn prefers_viewer(&self, entry: &Entry) -> bool {
        let exceptions = self.viewer_exceptions.trim();
        // An empty pattern is for everything.
        let is_exception =
            || !exceptions.is_empty() && Pattern::new(exceptions).matches(&entry.name);
        self.open_in_viewer && viewable::is_viewable(entry) && !is_exception()
    }

    pub fn toolbar_items(&self) -> &[Item] {
        self.toolbar_items.as_deref().unwrap_or(toolbar::usual())
    }

    /// Whoever puts everything back has the usual bar again.
    pub fn set_toolbar_items(&mut self, items: Vec<Item>) {
        self.toolbar_items = (items != toolbar::usual()).then_some(items);
    }

    pub fn thumbnail_cache_bytes(&self) -> u64 {
        self.thumbnail_cache.saturating_mul(1 << 20)
    }
}

/// How the window looked when the program ended.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Window {
    /// Inside of the frame, in the units of the system.
    pub size: [f32; 2],
    /// The corner of the frame, in pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub corner: Option<[i32; 2]>,
    pub maximized: bool,
    /// Part of the width that the left pane takes.
    pub split: f32,
    pub active_pane: usize,
    pub panes: [Tabs; 2],
}

impl Default for Window {
    fn default() -> Self {
        Self {
            size: [1280.0, 800.0],
            corner: None,
            maximized: false,
            split: 0.5,
            active_pane: 0,
            panes: Default::default(),
        }
    }
}

/// The tabs of a pane.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(from = "KeptTabs")]
pub struct Tabs {
    pub list: Vec<SavedTab>,
    pub active: usize,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedTab {
    /// Like in the history.
    #[serde(flatten)]
    pub place: Visit,
    pub view: View,
    /// From the user. Empty for the usual name.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_locked: bool,
}

/// What is in the file. Before version 1.7, there were lists for folders of this computer.
#[derive(Default, Deserialize)]
#[serde(default)]
struct KeptTabs {
    list: Vec<SavedTab>,
    active: usize,
    folders: Vec<VPath>,
    views: Vec<View>,
    names: Vec<String>,
    locked: Vec<bool>,
}

impl From<KeptTabs> for Tabs {
    fn from(mut kept: KeptTabs) -> Self {
        for (index, path) in kept.folders.into_iter().enumerate() {
            kept.list.push(SavedTab {
                place: Visit {
                    path,
                    ..Visit::default()
                },
                view: kept.views.get(index).copied().unwrap_or_default(),
                name: kept.names.get(index).cloned().unwrap_or_default(),
                is_locked: kept.locked.get(index).copied().unwrap_or_default(),
            });
        }
        Self {
            list: kept.list,
            active: kept.active,
        }
    }
}

/// If this file is next to the program, everything is kept there too.
pub const PORTABLE: &str = "portable.txt";

/// The folder with the files of the program. Tests keep nothing.
#[derive(Debug, Clone, Default)]
pub struct Storage {
    folder: Option<PathBuf>,
    /// For what can be made again at any time.
    cache: Option<PathBuf>,
}

impl Storage {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            cache: Some(folder.join("cache")),
            folder: Some(folder),
        }
    }

    /// Where everything is unless the user names another folder.
    pub fn of_program(program: Option<&Path>) -> Self {
        match program.and_then(Path::parent) {
            Some(folder) if folder.join(PORTABLE).is_file() => Self::new(folder.join("settings")),
            _ => Self::of_the_user(),
        }
    }

    fn of_the_user() -> Self {
        let name = if cfg!(windows) {
            "Ferro Commander"
        } else {
            "ferro-commander"
        };
        Self {
            folder: dirs::config_dir().map(|folder| folder.join(name)),
            cache: dirs::cache_dir().map(|folder| folder.join(name)),
        }
    }

    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    pub fn cache(&self) -> Option<&Path> {
        self.cache.as_deref()
    }

    /// Reads a file. One that is broken is kept under another name, because the
    /// next save would destroy it.
    pub fn load<T: DeserializeOwned + Default>(&self, name: &str) -> T {
        let Some(path) = self.folder.as_ref().map(|folder| folder.join(name)) else {
            return T::default();
        };
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    log::error!("cannot read {}: {error}", path.display());
                }
                return T::default();
            }
        };
        serde_json::from_str(&text).unwrap_or_else(|error| {
            log::error!("cannot understand {}: {error}", path.display());
            let _ = fs::rename(&path, path.with_extension("broken.json"));
            T::default()
        })
    }

    /// Replaces a file in one step, so that a crash leaves the old one.
    pub fn save(&self, name: &str, value: &impl Serialize) -> io::Result<()> {
        let Some(folder) = &self.folder else {
            return Ok(());
        };
        fs::create_dir_all(folder)?;
        let path = folder.join(name);
        let new = folder.join(format!("{name}.new"));
        fs::write(&new, serde_json::to_string_pretty(value)?)?;
        fs::rename(&new, &path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_portable_program_keeps_everything_next_to_it() {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("ferrocmd");
        let of_program = || Storage::of_program(Some(&program));
        let of_the_user = Storage::of_the_user();
        assert_eq!(of_program().folder(), of_the_user.folder());
        assert_eq!(Storage::of_program(None).folder(), of_the_user.folder());

        fs::write(folder.path().join(PORTABLE), "").unwrap();
        let own = folder.path().join("settings");
        assert_eq!(of_program().folder(), Some(&*own));
        assert_eq!(of_program().cache(), Some(&*own.join("cache")));
        assert!(!own.exists());
    }

    #[test]
    fn tabs_of_older_versions_are_understood() {
        let old = r#"{"folders": ["/a", "/b"], "names": ["", "Work"], "active": 1}"#;
        let tabs: Tabs = serde_json::from_str(old).unwrap();
        let [a, b] = tabs.list.as_slice() else {
            panic!("{tabs:?}")
        };
        assert_eq!((a.place.path.as_str(), a.name.as_str()), ("/a", ""));
        assert_eq!((b.place.path.as_str(), b.name.as_str()), ("/b", "Work"));
        assert_eq!((tabs.active, b.is_locked), (1, false));

        let text = serde_json::to_string(&tabs).unwrap();
        assert!(!text.contains("folders"), "{text}");
        assert_eq!(serde_json::from_str::<Tabs>(&text).unwrap(), tabs);
    }

    #[test]
    fn proxy_servers_have_an_address() {
        let address = |kind, host: &str, port, user: &str| {
            let proxy = Proxy {
                kind,
                host: host.into(),
                port,
                user: user.into(),
                has_password: false,
            };
            assert!(proxy.is_on());
            proxy.address("s@e:c%r/et 中")
        };
        use ProxyKind::{Http, Socks5};
        let cases = [
            (Http, "proxy.example", None, "http://proxy.example:8080"),
            (Http, "proxy.example:81", None, "http://proxy.example:81"),
            (
                Http,
                "proxy.example:81",
                Some(82),
                "http://proxy.example:82",
            ),
            (
                Http,
                " http://proxy.example:81/ ",
                None,
                "http://proxy.example:81",
            ),
            (
                Socks5,
                "proxy.example",
                None,
                "socks5h://proxy.example:1080",
            ),
            (Socks5, "2001:db8::1", Some(9), "socks5h://[2001:db8::1]:9"),
            (Socks5, "[2001:db8::1]:9", None, "socks5h://[2001:db8::1]:9"),
        ];
        for (kind, host, port, expected) in cases {
            assert_eq!(address(kind, host, port, ""), expected);
        }
        let expected = "http://a%20b:s%40e%3Ac%25r%2Fet%20%E4%B8%AD@proxy.example:8080";
        assert_eq!(address(Http, "proxy.example", None, "a b"), expected);
        assert!(!Proxy::default().is_on());
    }

    #[test]
    fn large_files_have_a_limit() {
        let settings = |ask_for_large_files, large_file| Settings {
            ask_for_large_files,
            large_file,
            ..Default::default()
        };
        assert_eq!(Settings::default().copying().ask_above, Some(104_857_600));
        assert_eq!(settings(true, 0).copying().ask_above, Some(0));
        assert_eq!(settings(true, u64::MAX).copying().ask_above, Some(u64::MAX));
        assert_eq!(settings(false, 1).copying().ask_above, None);
        // Files of older versions do not mention it.
        let old: Settings = serde_json::from_str(r#"{"zoom": 1.0}"#).unwrap();
        assert_eq!(old, Settings::default());
    }

    #[test]
    fn settings_survive_a_round_trip() {
        let folder = tempfile::tempdir().unwrap();
        let storage = Storage::new(folder.path().join("new"));
        assert_eq!(storage.load::<Settings>("s.json"), Settings::default());
        let settings = Settings {
            language: Language::TraditionalChinese,
            theme: Theme::Dark,
            file_icons: FileIcons::System,
            text_zoom: 1.5,
            text_font: Some(fonts::Choice {
                family: "Some Mono".into(),
                files: vec!["/some/mono.ttf".into()],
            }),
            ask_for_large_files: false,
            large_file: 5000,
            favorites: vec![Favorite::connection(1)],
            last_renaming: Some(Rule {
                name: "[C]".into(),
                ..Rule::default()
            }),
            toolbar: false,
            toolbar_items: Some(vec![
                Item::command(crate::keys::Command::Copy),
                Item::Separator,
                Item::Program {
                    line: "x \"{file}\"".into(),
                    title: "X".into(),
                    icon: String::new(),
                },
            ]),
            keys: [(
                "Copy".to_owned(),
                keys::Wanted::Several(vec!["Alt+C".into()]),
            )]
            .into(),
            ..Default::default()
        };
        storage.save("s.json", &settings).unwrap();
        storage.save("s.json", &settings).unwrap();
        assert_eq!(storage.load::<Settings>("s.json"), settings);
        assert_eq!(fs::read_dir(storage.folder().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn old_new_and_broken_files_are_no_problem() {
        let folder = tempfile::tempdir().unwrap();
        let storage = Storage::new(folder.path().to_owned());
        let file = folder.path().join("s.json");
        fs::write(&file, r#"{"compact": true, "from_the_future": 1}"#).unwrap();
        let settings: Settings = storage.load("s.json");
        assert!(settings.compact && settings.sidebar);
        assert_eq!(settings.last_renaming, None);
        assert!(!settings.open_in_viewer);
        assert_eq!(settings.viewer_exceptions, viewable::EXCEPTIONS);
        // Nothing is written about what was not used so far.
        storage.save("s.json", &settings).unwrap();
        assert!(!fs::read_to_string(&file).unwrap().contains("last_renaming"));

        fs::write(&file, "{broken").unwrap();
        assert_eq!(storage.load::<Settings>("s.json"), Settings::default());
        let kept = fs::read_to_string(folder.path().join("s.broken.json")).unwrap();
        assert_eq!(kept, "{broken");
    }
}
