//! Themes with icons, as <https://specifications.freedesktop.org/icon-theme-spec/> says.

use crate::programs::desktop::groups;
use std::{collections::HashMap, fs, ops::RangeInclusive, path::PathBuf};

/// It has what no other theme has.
pub const LAST: &str = "hicolor";

pub struct Theme {
    /// Its folders, since users can add icons to a theme of the system.
    places: Vec<PathBuf>,
    folders: Vec<Folder>,
    parents: Vec<String>,
}

/// What icons are for. Parts of a theme with others are left out.
pub type Contexts = &'static [&'static str];

pub const FILES: Contexts = &["MimeTypes", "Places"];
/// Programs can have icons of any kind.
pub const ANY: Contexts = &[];

/// A part of a theme with icons for one purpose.
struct Folder {
    name: String,
    /// The sizes that its icons are good for.
    pixels: RangeInclusive<u32>,
}

impl Folder {
    fn read(name: &str, about: &HashMap<String, String>, contexts: Contexts) -> Option<Self> {
        let is_wanted = |context: &String| {
            let is_same = |name: &&str| name.eq_ignore_ascii_case(context);
            contexts.is_empty() || contexts.iter().any(is_same)
        };
        if !about.get("Context").is_none_or(is_wanted) {
            return None;
        }
        let number = |key| about.get(key)?.parse::<u32>().ok();
        let (size, scale) = (number("Size")?, number("Scale").unwrap_or(1));
        let (least, most) = match about.get("Type").is_some_and(|kind| kind == "Scalable") {
            true => (number("MinSize"), number("MaxSize")),
            false => (None, None),
        };
        let pixels = |points: Option<u32>| points.unwrap_or(size).saturating_mul(scale);
        Some(Self {
            name: name.to_owned(),
            pixels: pixels(least)..=pixels(most),
        })
    }

    /// The best one is the least: made for this size, or for a larger one.
    fn rank(&self, pixels: u32) -> impl Ord {
        let (least, most) = (*self.pixels.start(), *self.pixels.end());
        let is_smaller = most < pixels;
        let distance = least.saturating_sub(pixels) + pixels.saturating_sub(most);
        // Someone may have made the one for only one size with more care.
        (is_smaller, distance, most.saturating_sub(least))
    }
}

impl Theme {
    pub fn read(places: &[PathBuf], name: &str, contexts: Contexts) -> Option<Self> {
        if name.is_empty() || name.starts_with('.') || name.contains('/') {
            return None;
        }
        let places = places.iter().map(|place| place.join(name));
        let places: Vec<_> = places.filter(|place| place.is_dir()).collect();
        let index = |place: &PathBuf| fs::read_to_string(place.join("index.theme")).ok();
        let groups = groups(&places.iter().find_map(index)?);
        let about = groups.get("Icon Theme")?;
        let names = |key: &str| {
            let names = about.get(key).map_or("", String::as_str).split(',');
            names.map(str::trim).filter(|name| !name.is_empty())
        };
        let folders = names("Directories").chain(names("ScaledDirectories"));
        let folders = folders.filter_map(|name| Folder::read(name, groups.get(name)?, contexts));
        Some(Self {
            folders: folders.collect(),
            parents: names("Inherits").map(str::to_owned).collect(),
            places,
        })
    }

    pub fn has(&self, icon: &str) -> bool {
        self.files(icon, 16).next().is_some()
    }

    /// The files with an icon, the best one for a size first.
    pub fn files(&self, icon: &str, pixels: u32) -> impl Iterator<Item = PathBuf> {
        let mut folders: Vec<_> = self.folders.iter().collect();
        folders.sort_by_key(|folder| folder.rank(pixels));
        let files = folders.into_iter().flat_map(move |folder| {
            let places = self.places.iter().map(|place| place.join(&folder.name));
            places.flat_map(move |place| {
                ["png", "svg"].map(|extension| place.join(format!("{icon}.{extension}")))
            })
        });
        files.filter(|file| file.is_file())
    }
}

/// The first of the themes that exists, and all others that it inherits from.
pub fn with_parents(places: &[PathBuf], names: &[String], contexts: Contexts) -> Vec<Theme> {
    let first = |name: &String| Some((name.clone(), Theme::read(places, name, contexts)?));
    let Some((name, theme)) = names.iter().find_map(first) else {
        return Vec::new();
    };
    let mut known = vec![name, LAST.to_owned()];
    // What a parent inherits comes before the next parent.
    let mut waiting: Vec<String> = theme.parents.iter().rev().cloned().collect();
    let mut themes = vec![theme];
    while let Some(name) = waiting.pop() {
        if known.contains(&name) {
            continue;
        }
        if let Some(theme) = Theme::read(places, &name, contexts) {
            waiting.extend(theme.parents.iter().rev().cloned());
            themes.push(theme);
        }
        known.push(name);
    }
    themes.extend(Theme::read(places, LAST, contexts));
    themes
}
