//! Which theme the desktop uses. Every one keeps it somewhere else.

use crate::programs::desktop::{Dirs, groups};
use std::{env, fs, process::Command};
use x11rb::{
    connection::Connection as _,
    protocol::xproto::{AtomEnum, ConnectionExt as _},
};

/// Desktops with a file for all settings: the name of the desktop, the file, group and key
/// in it, and what is used without the file.
const FILES: [(&str, &str, &str, &str, &str); 2] = [
    ("kde", "kdeglobals", "Icons", "Theme", "breeze"),
    ("lxqt", "lxqt/lxqt.conf", "General", "icon_theme", "oxygen"),
];

/// Desktops that use the settings of Gnome.
const GNOMES: [&str; 5] = ["gnome", "unity", "budgie", "pantheon", "ubuntu"];

/// Names of themes, the most likely one first.
pub fn names(dirs: &Dirs) -> Vec<String> {
    all(dirs, of_gnome, of_the_screen)
}

fn all(
    dirs: &Dirs,
    of_gnome: impl Fn() -> Option<String>,
    of_the_screen: impl Fn() -> Option<String>,
) -> Vec<String> {
    let is = |name: &str| dirs.desktops.iter().any(|desktop| desktop.contains(name));
    let mut names = Vec::new();
    for (desktop, file, group, key, usual) in FILES {
        if is(desktop) {
            names.extend(value(dirs, file, group, key));
            names.push(usual.to_owned());
        }
    }
    let is_gnome = GNOMES.into_iter().any(is);
    if is_gnome {
        names.extend(of_gnome());
    }
    // Asked by programs with GTK in many desktops
    names.extend(of_the_screen());
    for version in ["gtk-4.0", "gtk-3.0"] {
        let file = format!("{version}/settings.ini");
        names.extend(value(dirs, &file, "Settings", "gtk-icon-theme-name"));
    }
    if !is_gnome {
        names.extend(of_gnome());
    }
    names.extend(["Adwaita", "breeze"].map(str::to_owned));
    names
}

/// A setting from the most important file that has it.
fn value(dirs: &Dirs, file: &str, group: &str, key: &str) -> Option<String> {
    let mut files = dirs.config.iter().map(|dir| dir.join(file));
    files.find_map(|file| {
        let groups = groups(&fs::read_to_string(file).ok()?);
        let name = groups.get(group)?.get(key)?;
        Some(name.trim_matches('"').to_owned())
    })
}

/// From the program that comes with the settings of Gnome.
fn of_gnome() -> Option<String> {
    let mut command = Command::new("gsettings");
    command.args(["get", "org.gnome.desktop.interface", "icon-theme"]);
    let output = command.output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    let name = text.trim().trim_matches('\'');
    (output.status.success() && !name.is_empty()).then(|| name.to_owned())
}

/// From the settings that desktops give to all programs on an X11 screen, see
/// <https://specifications.freedesktop.org/xsettings-spec/>.
fn of_the_screen() -> Option<String> {
    env::var_os("DISPLAY")?;
    let (connection, screen) = x11rb::connect(None).ok()?;
    let atom = |name: &str| {
        let reply = connection.intern_atom(false, name.as_bytes()).ok()?;
        Some(reply.reply().ok()?.atom)
    };
    let owner = atom(&format!("_XSETTINGS_S{screen}"))?;
    let owner = connection.get_selection_owner(owner).ok()?.reply().ok()?;
    if owner.owner == x11rb::NONE {
        return None;
    }
    let property = atom("_XSETTINGS_SETTINGS")?;
    let most = connection.setup().maximum_request_length.into();
    let data = connection.get_property(false, owner.owner, property, AtomEnum::ANY, 0, most);
    let data = data.ok()?.reply().ok()?.value;
    setting(&data, "Net/IconThemeName")
}

/// Finds a text in such settings.
fn setting(data: &[u8], wanted: &str) -> Option<String> {
    let is_big = *data.first()? == 1;
    let number = |bytes: &[u8]| {
        let add = |all: usize, byte: &u8| all << 8 | usize::from(*byte);
        match is_big {
            true => bytes.iter().fold(0, add),
            false => bytes.iter().rev().fold(0, add),
        }
    };
    let mut rest = data.get(8..)?;
    let mut take = |count: usize| {
        // Everything begins at a multiple of four.
        let part = rest.get(..count)?;
        rest = rest.get(count.next_multiple_of(4)..).unwrap_or_default();
        Some(part)
    };
    for _ in 0..number(take(4)?) {
        let start = take(4)?;
        let name = take(number(&start[2..]))?;
        // When it was changed
        take(4)?;
        match start[0] {
            0 => {
                take(4)?;
            }
            1 => {
                let length = number(take(4)?);
                let text = take(length)?;
                if name == wanted.as_bytes() {
                    return Some(String::from_utf8_lossy(text).into_owned());
                }
            }
            2 => {
                take(8)?;
            }
            _ => return None,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(desktops: &[&str], files: &[(&str, &str)]) -> (tempfile::TempDir, Dirs) {
        let folder = tempfile::tempdir().unwrap();
        for (name, text) in files {
            let path = folder.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let dirs = Dirs {
            config: ["user", "system"]
                .map(|name| folder.path().join(name))
                .into(),
            data: Vec::new(),
            desktops: desktops.iter().map(|name| (*name).to_owned()).collect(),
        };
        (folder, dirs)
    }

    /// The first names, without those that are always there.
    fn order(desktops: &[&str], files: &[(&str, &str)]) -> String {
        let (_folder, dirs) = sample(desktops, files);
        let names = all(&dirs, || Some("G".into()), || Some("X".into()));
        let (usual, names) = names.split_last_chunk().map(|(a, b)| (b, a)).unwrap();
        assert_eq!(*usual, ["Adwaita", "breeze"]);
        names.join(" ")
    }

    #[test]
    fn every_desktop_has_its_own_place() {
        let gtk = (
            "user/gtk-3.0/settings.ini",
            "[Settings]\ngtk-icon-theme-name = T3\n",
        );
        assert_eq!(order(&["ubuntu", "gnome"], &[gtk]), "G X T3");
        assert_eq!(order(&["xfce"], &[gtk]), "X T3 G");
        assert_eq!(order(&["x-cinnamon"], &[]), "X G");
        assert_eq!(order(&["sway"], &[gtk]), "X T3 G");
        assert_eq!(order(&[""], &[]), "X G");
        let newer = (
            "system/gtk-4.0/settings.ini",
            "[Settings]\ngtk-icon-theme-name=T4\n",
        );
        assert_eq!(order(&[], &[gtk, newer]), "X T4 T3 G");

        let kde = (
            "user/kdeglobals",
            "[General]\nTheme=no\n[Icons]\nTheme=breeze-dark\n",
        );
        assert_eq!(order(&["kde"], &[kde]), "breeze-dark breeze X G");
        assert_eq!(order(&["kde"], &[]), "breeze X G");
        assert_eq!(order(&["gnome"], &[kde]), "G X");
        let system = ("system/kdeglobals", "[Icons]\nTheme=other\n");
        assert_eq!(order(&["kde"], &[system, kde]), "breeze-dark breeze X G");
        assert_eq!(order(&["kde"], &[system]), "other breeze X G");
        let lxqt = ("user/lxqt/lxqt.conf", "[General]\nicon_theme=\"Papirus\"\n");
        assert_eq!(order(&["lxqt"], &[lxqt]), "Papirus oxygen X G");
    }

    /// Settings as a desktop writes them.
    fn data(is_big: bool) -> Vec<u8> {
        let short = |n: usize| match is_big {
            true => (n as u16).to_be_bytes(),
            false => (n as u16).to_le_bytes(),
        };
        let long = |n: usize| match is_big {
            true => (n as u32).to_be_bytes(),
            false => (n as u32).to_le_bytes(),
        };
        let mut data = vec![u8::from(is_big), 0, 0, 0];
        data.extend(long(77));
        data.extend(long(4));
        let mut add = |kind: u8, name: &str, value: &[u8]| {
            data.extend([kind, 0]);
            data.extend(short(name.len()));
            data.extend(name.as_bytes());
            data.resize(data.len().next_multiple_of(4), 0);
            data.extend(long(5));
            if kind == 1 {
                data.extend(long(value.len()));
            }
            data.extend(value);
            data.resize(data.len().next_multiple_of(4), 0);
        };
        add(0, "Net/DoubleClickTime", &long(400));
        add(2, "Some/Color", &[0; 8]);
        add(1, "Net/ThemeName", b"Any");
        add(1, "Net/IconThemeName", b"Mint-Y");
        data
    }

    #[test]
    fn settings_of_the_screen_are_understood() {
        for is_big in [false, true] {
            let data = data(is_big);
            let name = |wanted| setting(&data, wanted);
            assert_eq!(name("Net/IconThemeName").as_deref(), Some("Mint-Y"));
            assert_eq!(name("Net/ThemeName").as_deref(), Some("Any"));
            assert_eq!(name("Net/DoubleClickTime"), None);
            assert_eq!(name("Net"), None);
            // Whatever is missing, nothing breaks.
            for end in 0..data.len() - 2 {
                assert_eq!(setting(&data[..end], "Net/IconThemeName"), None, "{end}");
            }
        }
    }
}
