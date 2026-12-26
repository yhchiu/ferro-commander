//! Fonts that the user chooses instead of ours, and those that help out with the characters
//! that these do not have.

use crate::{
    background::Task,
    system_fonts::{self, Region},
    theme::{self, Chosen},
};
use egui::{Context, FontData, epaint::text::VariationCoords};
use fontdb::{Database, FaceInfo, ID, Language, Source, Stretch, Style};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};
use ttf_parser::{Face, Tag};

/// The usual one, medium and semibold, which are the weights of the interface.
const WEIGHTS: [u16; 3] = [400, 500, 600];

/// A chosen font as the settings keep it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub family: String,
    /// Where its weights were the last time. With them, the program does not have to look at
    /// all fonts when it starts.
    pub files: Vec<String>,
}

/// What the user can choose a font for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Interface,
    /// The contents of files.
    Texts,
}

/// Fonts that only differ in their weight, as far as the program is concerned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Family {
    /// In several languages, English first.
    names: Vec<(String, Language)>,
    /// Whether all characters have the same width.
    is_fixed: bool,
    files: Vec<String>,
}

impl Family {
    /// The name in the settings, whatever the language is.
    pub fn name(&self) -> &str {
        &self.names[0].0
    }

    /// The name for the user.
    pub fn title(&self, is_chinese: bool) -> &str {
        let find = |region: &str| {
            let mut names = self.names.iter();
            names.find(|(_, language)| {
                let is_there = region.is_empty() || language.region() == region;
                language.primary_language() == "Chinese" && is_there
            })
        };
        let chinese = || find("Taiwan").or_else(|| find(""));
        let name = is_chinese.then(chinese).flatten();
        name.map_or(self.name(), |(name, _)| name)
    }

    /// Whether one of its names has these words, which are in small letters.
    pub fn is_like(&self, words: &str) -> bool {
        let mut names = self.names.iter();
        names.any(|(name, _)| name.to_lowercase().contains(words))
    }

    pub fn suits(&self, purpose: Purpose) -> bool {
        purpose == Purpose::Interface || self.is_fixed
    }

    pub fn choice(&self) -> Choice {
        Choice {
            family: self.name().to_owned(),
            files: self.files.clone(),
        }
    }
}

/// Where the fonts to choose from are.
#[derive(Debug, Clone)]
pub enum Place {
    System,
    Folder(PathBuf),
}

impl Place {
    /// Takes a moment, because every font is opened.
    fn families(&self) -> Vec<Family> {
        let mut database = Database::new();
        match self {
            Self::System => database.load_system_fonts(),
            Self::Folder(folder) => database.load_fonts_dir(folder),
        }
        families(&database)
    }
}

/// One file of a family, or one font of a file with several.
struct Cut {
    id: ID,
    /// How far it is from the usual width.
    stretch: u16,
    /// The weights it can have, which are the same if it cannot be changed.
    lightest: f32,
    boldest: f32,
    is_fixed: bool,
}

impl Cut {
    /// `None` if the font has no usual letters that could be drawn.
    fn new(database: &Database, info: &FaceInfo) -> Option<Self> {
        if info.style != Style::Normal {
            return None;
        }
        let read = |data: &[u8], index: u32| {
            let face = Face::parse(data, index).ok()?;
            // Characters that are often confused, and wide and narrow ones.
            let mut widths = "aiMW01.".chars().map(|character| {
                let glyph = face.glyph_index(character)?;
                system_fonts::draws(&face, character).then_some(())?;
                face.glyph_hor_advance(glyph)
            });
            let first = widths.next()??;
            let mut is_fixed = true;
            for width in widths {
                is_fixed &= width? == first;
            }
            let mut axes = face.variation_axes().into_iter();
            let axis = axes.find(|axis| axis.tag == Tag::from_bytes(b"wght"));
            let own = f32::from(info.weight.0);
            Some(Self {
                id: info.id,
                stretch: info
                    .stretch
                    .to_number()
                    .abs_diff(Stretch::Normal.to_number()),
                lightest: axis.map_or(own, |axis| axis.min_value),
                boldest: axis.map_or(own, |axis| axis.max_value),
                is_fixed,
            })
        };
        database.with_face_data(info.id, read).flatten()
    }

    fn distance(&self, weight: f32) -> f32 {
        (self.lightest - weight).max(weight - self.boldest).max(0.0)
    }
}

/// The cut that is nearest to each of the [`WEIGHTS`].
fn nearest(cuts: &[Cut]) -> Option<[&Cut; 3]> {
    let nearest = WEIGHTS.map(|weight| {
        let weight = f32::from(weight);
        cuts.iter().min_by(|a, b| {
            let rank = |cut: &Cut| (cut.distance(weight), cut.lightest);
            let (left, right) = (rank(a), rank(b));
            let stretch = a.stretch.cmp(&b.stretch);
            // The lighter one if both are as far away.
            let weight = || left.0.total_cmp(&right.0).then(left.1.total_cmp(&right.1));
            stretch.then_with(weight)
        })
    });
    let [Some(usual), Some(medium), Some(semibold)] = nearest else {
        return None;
    };
    Some([usual, medium, semibold])
}

/// All families that can be used, sorted by their names.
fn families(database: &Database) -> Vec<Family> {
    let mut groups: BTreeMap<(String, &str), Vec<&FaceInfo>> = BTreeMap::new();
    for face in database.faces() {
        // Names of this kind are not meant to be shown.
        let mut names = face.families.iter().map(|(name, _)| &**name);
        if let Some(name) = names.next().filter(|name| !name.starts_with(['.', '@'])) {
            let key = (name.to_lowercase(), name);
            groups.entry(key).or_default().push(face);
        }
    }
    let family = |faces: Vec<&FaceInfo>| {
        let cuts: Vec<_> = faces
            .iter()
            .filter_map(|face| Cut::new(database, face))
            .collect();
        let nearest = nearest(&cuts)?;
        let mut files = Vec::new();
        for cut in nearest {
            let (source, _) = database.face_source(cut.id)?;
            let file = match &source {
                Source::File(path) | Source::SharedFile(path, _) => path.to_str(),
                Source::Binary(_) => None,
            };
            files.extend(file.map(str::to_owned));
        }
        files.dedup();
        Some(Family {
            names: database.face(nearest[0].id)?.families.clone(),
            is_fixed: nearest[0].is_fixed,
            files,
        })
    };
    groups.into_values().filter_map(family).collect()
}

/// Opens a font in the three weights. `None` if it is not where it was.
fn open(choice: &Choice) -> Option<[FontData; 3]> {
    let mut database = Database::new();
    for file in &choice.files {
        database.load_font_file(file).ok()?;
    }
    let is_wanted = |face: &&FaceInfo| face.families.iter().any(|(name, _)| *name == choice.family);
    let faces: Vec<_> = database.faces().filter(is_wanted).collect();
    let cuts: Vec<_> = faces
        .iter()
        .filter_map(|face| Cut::new(&database, face))
        .collect();
    let mut opened = Vec::new();
    for (cut, weight) in nearest(&cuts)?.into_iter().zip(WEIGHTS) {
        let mut font = system_fonts::open(&mut database, cut.id)?;
        if cut.lightest < cut.boldest {
            let weight = f32::from(weight).clamp(cut.lightest, cut.boldest);
            font.tweak.coords = VariationCoords::new([(b"wght", weight)]);
        }
        opened.push(font);
    }
    opened.try_into().ok()
}

/// What is chosen for one purpose.
#[derive(Default)]
struct Slot {
    choice: Option<Choice>,
    /// `None` if there is no choice, or if the font could not be opened.
    data: Option<[FontData; 3]>,
}

impl Slot {
    fn new(choice: Option<Choice>) -> Self {
        Self {
            data: choice.as_ref().and_then(open),
            choice,
        }
    }

    fn is_missing(&self) -> bool {
        self.choice.is_some() && self.data.is_none()
    }

    /// Looks for the font among all of them. Returns whether it was somewhere else than the
    /// settings say.
    fn find(&mut self, families: &[Family]) -> bool {
        let Some(choice) = self.choice.as_ref().filter(|_| self.is_missing()) else {
            return false;
        };
        let has_name =
            |family: &&Family| family.names.iter().any(|(name, _)| *name == choice.family);
        let Some(family) = families.iter().find(has_name) else {
            return false;
        };
        let found = Self::new(Some(family.choice()));
        let is_opened = found.data.is_some();
        if is_opened {
            *self = found;
        }
        is_opened
    }
}

/// All fonts except for those that are part of the program.
pub struct Fonts {
    place: Place,
    interface: Slot,
    texts: Slot,
    /// Those to choose from, as soon as someone asked for them.
    families: Option<Vec<Family>>,
    listing: Option<Task<Vec<Family>>>,
    /// Fonts for the characters that the others do not have.
    others: Vec<(String, FontData)>,
    finding: Option<Task<Vec<(String, FontData)>>>,
}

impl Fonts {
    /// Uses the chosen fonts right away, so that the window does not appear with others. The
    /// ones for missing characters of a region follow if one is given.
    pub fn new(
        context: &Context,
        place: Place,
        region: Option<Region>,
        [interface, texts]: [Option<Choice>; 2],
    ) -> Self {
        let find = |region| Task::start(context, move || Ok(system_fonts::find(region)));
        let mut fonts = Self {
            place,
            interface: Slot::new(interface),
            texts: Slot::new(texts),
            families: None,
            listing: None,
            others: Vec::new(),
            finding: region.map(find),
        };
        if fonts.interface.data.is_some() || fonts.texts.data.is_some() {
            fonts.install(context);
        }
        fonts.look_for_missing(context);
        fonts
    }

    fn install(&self, context: &Context) {
        let first = |[usual, ..]: [FontData; 3]| usual;
        let chosen = Chosen {
            interface: self.interface.data.clone(),
            fixed: self.texts.data.clone().map(first),
        };
        context.set_fonts(theme::fonts(chosen, self.others.clone()));
    }

    fn look_for_missing(&mut self, context: &Context) {
        if self.interface.is_missing() || self.texts.is_missing() {
            self.list(context);
        }
    }

    /// Finds out which fonts there are to choose from.
    pub fn list(&mut self, context: &Context) {
        if self.listing.is_none() {
            let place = self.place.clone();
            self.listing = Some(Task::start(context, move || Ok(place.families())));
        }
    }

    pub fn families(&self) -> Option<&[Family]> {
        self.families.as_deref()
    }

    /// Whether a font was chosen that is not on this computer.
    pub fn is_missing(&self, purpose: Purpose) -> bool {
        let slot = match purpose {
            Purpose::Interface => &self.interface,
            Purpose::Texts => &self.texts,
        };
        slot.is_missing() && self.listing.is_none()
    }

    pub fn is_idle(&self) -> bool {
        self.listing.is_none()
    }

    /// Takes over what the user chose.
    pub fn set(&mut self, context: &Context, choices: [&Option<Choice>; 2]) {
        let mut is_new = false;
        for (slot, choice) in [&mut self.interface, &mut self.texts]
            .into_iter()
            .zip(choices)
        {
            if slot.choice != *choice {
                *slot = Slot::new(choice.clone());
                is_new = true;
            }
        }
        if is_new {
            self.install(context);
            self.look_for_missing(context);
        }
    }

    /// Looks at what was found in the background. Returns the choices if a font is not where
    /// it was any more.
    pub fn poll(&mut self, context: &Context) -> Option<[Option<Choice>; 2]> {
        if let Some(Ok(others)) = self.finding.as_ref().and_then(Task::poll) {
            self.finding = None;
            self.others = others;
            self.install(context);
        }
        let families = self.listing.as_ref().and_then(Task::poll)?;
        self.listing = None;
        let families = self.families.insert(families.ok()?);
        let was_found = [self.interface.find(families), self.texts.find(families)];
        if was_found == [false, false] {
            return None;
        }
        self.install(context);
        Some([self.interface.choice.clone(), self.texts.choice.clone()])
    }
}

#[cfg(test)]
#[path = "../tests/common/fonts.rs"]
#[allow(dead_code, reason = "the tests of the window use the rest")]
mod samples;

#[cfg(test)]
mod tests {
    use super::{
        samples::{CHINA, ENGLISH, Parts, TAIWAN, collection, fill, hack, inter},
        *,
    };
    use std::fs;

    fn sans(name: &str, weight: u16) -> Parts {
        Parts::of(inter()).names(&[(name, ENGLISH)]).weight(weight)
    }

    /// Writes fonts to a folder and lists them.
    fn listed(folder: &std::path::Path, files: &[(&str, Vec<u8>)]) -> Vec<Family> {
        for (name, data) in files {
            fs::write(folder.join(name), data).unwrap();
        }
        Place::Folder(folder.to_owned()).families()
    }

    /// The names of the files that a family uses.
    fn files(family: &Family) -> Vec<&str> {
        let names = family
            .files
            .iter()
            .map(|file| file.rsplit(['/', '\\']).next());
        names.map(Option::unwrap).collect()
    }

    /// The weights that are set for the three weights of the interface.
    fn set_weights(family: &Family) -> Vec<Vec<f32>> {
        let fonts = open(&family.choice()).unwrap();
        let coords = fonts.iter().map(|font| font.tweak.coords.as_ref());
        coords
            .map(|all| all.iter().map(|(_, value)| *value).collect())
            .collect()
    }

    #[test]
    fn families_have_names_and_a_width() {
        let folder = tempfile::tempdir().unwrap();
        fill(folder.path());
        fs::write(folder.path().join("broken.ttf"), "no font").unwrap();
        let families = listed(folder.path(), &[]);
        let names: Vec<_> = families.iter().map(Family::name).collect();
        assert_eq!(
            names,
            ["Ferro Mono", "Ferro Sans"],
            "no font without letters"
        );
        let [mono, sans] = &families[..] else {
            panic!()
        };
        assert_eq!(
            (mono.title(false), mono.title(true)),
            ("Ferro Mono", "鐵等寬")
        );
        assert_eq!(
            (sans.title(false), sans.title(true)),
            ("Ferro Sans", "Ferro Sans")
        );
        assert!(mono.is_like("mono") && mono.is_like("等寬") && mono.is_like("等宽"));
        assert!(!mono.is_like("sans") && sans.is_like(""));
        assert!(mono.suits(Purpose::Texts) && !sans.suits(Purpose::Texts));
        assert!(mono.suits(Purpose::Interface) && sans.suits(Purpose::Interface));
        // Only simplified Chinese is better than English for those who read Chinese.
        let names = [("Ferro Song", ENGLISH), ("铁宋", CHINA)];
        let song = Parts::of(inter()).names(&names).write();
        let families = listed(folder.path(), &[("song.ttf", song)]);
        assert_eq!(families[2].title(true), "铁宋");
        assert_eq!(families[2].title(false), "Ferro Song");
        // The mark for a fixed width can be wrong, but not the widths.
        assert!(
            listed(folder.path(), &[("hack.ttf", hack())])
                .iter()
                .any(|f| f.is_fixed)
        );
    }

    #[test]
    fn the_nearest_weights_are_taken() {
        let folder = tempfile::tempdir().unwrap();
        let write = |name, weight| sans(name, weight).write();
        let all = [
            ("a4.ttf", write("A", 400)),
            ("a7.ttf", write("A", 700)),
            ("a3.ttf", write("A", 300)),
            ("b5.ttf", write("B", 500)),
            ("b6.ttf", write("B", 600)),
            ("b4.ttf", write("B", 400)),
            ("c9.ttf", write("C", 900)),
            ("d3.ttf", write("D", 300)),
            ("d5.ttf", write("D", 500)),
        ];
        let families = listed(folder.path(), &all);
        assert_eq!(files(&families[0]), ["a4.ttf", "a7.ttf"]);
        assert_eq!(files(&families[1]), ["b4.ttf", "b5.ttf", "b6.ttf"]);
        assert_eq!(files(&families[2]), ["c9.ttf"]);
        assert_eq!(
            files(&families[3]),
            ["d3.ttf", "d5.ttf"],
            "the lighter one of two"
        );
        let fonts = open(&families[0].choice()).unwrap();
        assert_eq!(fonts[0], fonts[1]);
        assert_ne!(fonts[1].font, fonts[2].font);
        assert_eq!(set_weights(&families[0]), [[0.0_f32; 0]; 3]);
    }

    #[test]
    fn variable_fonts_get_their_weight() {
        let folder = tempfile::tempdir().unwrap();
        let all = [
            ("a.ttf", sans("A", 400).weights(100, 900).write()),
            ("b.ttf", sans("B", 400).weights(300, 550).write()),
            // This one is nearer than the one that can be changed.
            ("c.ttf", sans("C", 400).weights(300, 500).write()),
            ("c6.ttf", sans("C", 600).write()),
        ];
        let families = listed(folder.path(), &all);
        assert_eq!(set_weights(&families[0]), [[400.0], [500.0], [600.0]]);
        assert_eq!(set_weights(&families[1]), [[400.0], [500.0], [550.0]]);
        assert_eq!(files(&families[2]), ["c.ttf", "c6.ttf"]);
        assert_eq!(
            set_weights(&families[2]),
            [vec![400.0], vec![500.0], vec![]]
        );
    }

    #[test]
    fn collections_have_several_families() {
        let folder = tempfile::tempdir().unwrap();
        let names = [("Second", ENGLISH), ("第二", TAIWAN)];
        let fonts = [
            sans("First", 400),
            Parts::of(&hack()).names(&names),
            sans("First", 700),
        ];
        let families = listed(folder.path(), &[("all.ttc", collection(&fonts))]);
        assert_eq!(families.len(), 2);
        assert_eq!(files(&families[0]), ["all.ttc"]);
        let index = |family: &Family| open(&family.choice()).unwrap().map(|font| font.index);
        assert_eq!(index(&families[0]), [0, 0, 2]);
        assert_eq!(index(&families[1]), [1, 1, 1]);
        assert_eq!(families[1].title(true), "第二");
    }

    #[test]
    fn the_start_looks_only_for_fonts_that_are_missing() {
        let folder = tempfile::tempdir().unwrap();
        fill(folder.path());
        let place = Place::Folder(folder.path().to_owned());
        let choice = place.families()[0].choice();
        let gone = Choice {
            files: vec!["gone.ttf".into()],
            ..choice.clone()
        };
        let context = Context::default();
        let is_looking =
            |choice| !Fonts::new(&context, place.clone(), None, [None, choice]).is_idle();
        assert!(!is_looking(None));
        assert!(!is_looking(Some(choice)));
        assert!(is_looking(Some(gone)));
    }

    #[test]
    fn a_font_that_moved_is_found_again() {
        let folder = tempfile::tempdir().unwrap();
        fill(folder.path());
        let families = Place::Folder(folder.path().to_owned()).families();
        let found = families[0].choice();
        assert!(!Slot::new(Some(found.clone())).is_missing());
        assert!(!Slot::new(None).is_missing());

        // Windows does not move a folder with a file that is in use, so it only looks as if
        // the files had been elsewhere.
        let before = |file: &String| {
            let name = std::path::Path::new(file).file_name().unwrap();
            folder.path().join("old").join(name).display().to_string()
        };
        let choice = Choice {
            files: found.files.iter().map(before).collect(),
            ..found
        };
        let mut slot = Slot::new(Some(choice.clone()));
        assert!(slot.is_missing());
        assert!(!slot.find(&[]), "it is not there");
        assert_eq!(slot.choice.as_ref(), Some(&choice), "the choice stays");
        assert!(slot.find(&families) && !slot.is_missing());
        assert_ne!(slot.choice.as_ref(), Some(&choice));
        assert!(!slot.find(&families), "it is where it should be");

        // Another font is in the file now. Windows does not let anybody write to one that is
        // in use, so the test looks at another file.
        let choice = slot.choice.clone().unwrap();
        assert!(choice.files.iter().all(|file| file.ends_with("mono.ttf")));
        let sans = |file: &String| file.replace("mono.ttf", "sans.ttf");
        let files = choice.files.iter().map(sans).collect();
        assert!(Slot::new(Some(Choice { files, ..choice })).is_missing());
    }
}
