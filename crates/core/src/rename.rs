//! Renaming one or many items.

use ferro_vfs::{Entry, ErrorKind, Need, Result, VPath, Vfs, VfsError};
use jiff::{Timestamp, tz::TimeZone};
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Case {
    #[default]
    Keep,
    Lower,
    Upper,
    /// Every word starts with a capital letter.
    Title,
}

/// How new names are made from old ones.
///
/// `name` and `extension` are templates in which these stand for something:
///
/// - `[N]` and `[E]`: the old name and extension. `[N2]` is the second
///   character, `[N2-5]` are the second to fifth, `[N2-]` all from the second on
/// - `[C]`: a counter
/// - `[P]`: name of the folder
/// - `[Y]`, `[M]`, `[D]`, `[h]`, `[m]`, `[s]`: parts of the modification time
/// - `[[]`: an opening bracket
///
/// Then `find` is replaced by `replace`, and the case is changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rule {
    pub name: String,
    pub extension: String,
    pub find: String,
    pub replace: String,
    /// Whether `find` is a regular expression. `replace` can then use `$1`.
    pub regex: bool,
    pub match_case: bool,
    pub case: Case,
    pub counter_start: i64,
    pub counter_step: i64,
    pub counter_digits: usize,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            name: "[N]".into(),
            extension: "[E]".into(),
            find: String::new(),
            replace: String::new(),
            regex: false,
            match_case: true,
            case: Case::Keep,
            counter_start: 1,
            counter_step: 1,
            counter_digits: 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    Invalid,
    /// Several items would get this name.
    Duplicate,
    /// An item that is not being renamed has this name.
    Exists,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub old: String,
    pub new: String,
    pub problem: Option<Problem>,
}

/// Shows what `rule` does to items, which are given with the folders they are
/// in. `others` are the remaining items of these folders. Fails if `find` is not
/// a valid expression.
pub fn preview(
    rule: &Rule,
    items: &[(VPath, Entry)],
    others: &HashSet<VPath>,
) -> Result<Vec<Row>, String> {
    let find = if rule.find.is_empty() {
        None
    } else {
        let pattern = if rule.regex {
            rule.find.clone()
        } else {
            regex::escape(&rule.find)
        };
        let regex = RegexBuilder::new(&pattern)
            .case_insensitive(!rule.match_case)
            .build();
        Some(regex.map_err(|error| error.to_string())?)
    };
    let new_names: Vec<_> = (0..)
        .zip(items)
        .map(|(index, (dir, entry))| new_name(rule, find.as_ref(), dir, entry, index))
        .collect();
    let mut uses: HashMap<(&VPath, &str), usize> = HashMap::new();
    for ((dir, _), name) in items.iter().zip(&new_names) {
        *uses.entry((dir, name)).or_default() += 1;
    }
    let rows = items.iter().zip(&new_names).map(|((dir, entry), new)| Row {
        old: entry.name.clone(),
        new: new.clone(),
        problem: if !is_valid(new) {
            Some(Problem::Invalid)
        } else if uses[&(dir, new.as_str())] > 1 {
            Some(Problem::Duplicate)
        } else if others.contains(&dir.child(new)) {
            Some(Problem::Exists)
        } else {
            None
        },
    });
    Ok(rows.collect())
}

/// Whether a file can have this name on any system. File systems may refuse
/// more names.
pub fn is_valid(name: &str) -> bool {
    !matches!(name, "" | "." | "..") && !name.contains(['/', '\0'])
}

fn new_name(rule: &Rule, find: Option<&Regex>, dir: &VPath, entry: &Entry, index: i64) -> String {
    let (stem, extension) = entry.split_name();
    let source = Source {
        stem,
        extension,
        folder: dir.name().unwrap_or(""),
        time: entry.modified,
        counter: rule
            .counter_start
            .saturating_add(rule.counter_step.saturating_mul(index)),
        digits: rule.counter_digits.min(20),
    };
    let mut name = expand(&rule.name, &source);
    let extension = expand(&rule.extension, &source);
    if !extension.is_empty() {
        name = format!("{name}.{extension}");
    }
    if let Some(find) = find {
        name = if rule.regex {
            find.replace_all(&name, rule.replace.as_str())
        } else {
            find.replace_all(&name, regex::NoExpand(&rule.replace))
        }
        .into_owned();
    }
    match rule.case {
        Case::Keep => name,
        Case::Lower => name.to_lowercase(),
        Case::Upper => name.to_uppercase(),
        Case::Title => title(&name),
    }
}

fn title(name: &str) -> String {
    let mut result = String::with_capacity(name.len());
    let mut inside_word = false;
    // The extension is not a word.
    let end = name.rfind('.').filter(|&dot| dot > 0).unwrap_or(name.len());
    for c in name[..end].chars() {
        if inside_word {
            result.extend(c.to_lowercase());
        } else {
            result.extend(c.to_uppercase());
        }
        inside_word = c.is_alphanumeric() || c == '\'';
    }
    result + &name[end..].to_lowercase()
}

struct Source<'a> {
    stem: &'a str,
    extension: &'a str,
    folder: &'a str,
    time: Option<i64>,
    counter: i64,
    digits: usize,
}

fn expand(template: &str, source: &Source) -> String {
    let mut result = String::new();
    let mut rest = template;
    while let Some(open) = rest.find('[') {
        result.push_str(&rest[..open]);
        rest = &rest[open..];
        if let Some(after) = rest.strip_prefix("[[]") {
            result.push('[');
            rest = after;
            continue;
        }
        let close = rest.find(']');
        match close.and_then(|close| Some((token(&rest[1..close], source)?, close))) {
            Some((text, close)) => {
                result.push_str(&text);
                rest = &rest[close + 1..];
            }
            // Not one of ours, so it is meant literally.
            None => {
                result.push('[');
                rest = &rest[1..];
            }
        }
    }
    result + rest
}

fn token(token: &str, source: &Source) -> Option<String> {
    let mut chars = token.chars();
    let kind = chars.next()?;
    let range = chars.as_str();
    match kind {
        'N' => return part(source.stem, range),
        'E' => return part(source.extension, range),
        'P' => return part(source.folder, range),
        _ if !range.is_empty() => return None,
        'C' => {
            let (sign, value) = match source.counter {
                negative @ ..0 => ("-", negative.unsigned_abs()),
                value => ("", value.unsigned_abs()),
            };
            return Some(format!("{sign}{value:0width$}", width = source.digits));
        }
        _ => {}
    }
    if !"YMDhms".contains(kind) {
        return None;
    }
    let Some(time) = source
        .time
        .and_then(|t| Timestamp::from_millisecond(t).ok())
    else {
        return Some(String::new());
    };
    let time = time.to_zoned(TimeZone::system());
    Some(match kind {
        'Y' => format!("{:04}", time.year()),
        'M' => format!("{:02}", time.month()),
        'D' => format!("{:02}", time.day()),
        'h' => format!("{:02}", time.hour()),
        'm' => format!("{:02}", time.minute()),
        _ => format!("{:02}", time.second()),
    })
}

/// Characters of `text` chosen by ``, `3`, `3-5` or `3-`, counted from 1.
fn part(text: &str, range: &str) -> Option<String> {
    if range.is_empty() {
        return Some(text.to_owned());
    }
    let (first, last) = match range.split_once('-') {
        None => {
            let position: usize = range.parse().ok()?;
            (position, position)
        }
        Some((first, "")) => (first.parse().ok()?, usize::MAX),
        Some((first, last)) => (first.parse().ok()?, last.parse().ok()?),
    };
    let skip = first.checked_sub(1)?;
    Some(
        text.chars()
            .skip(skip)
            .take(last.saturating_sub(skip))
            .collect(),
    )
}

/// Renames one item, never replacing another one.
pub fn rename(fs: &dyn Vfs, dir: &VPath, old: &str, new: &str) -> Result<()> {
    change(fs, dir, old, new).map_err(|failure| failure.error)
}

/// Why an item does not have its new name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub error: VfsError,
    /// The name that it has now if it did not get the old one back either.
    pub left_as: Option<String>,
}

impl From<VfsError> for Failure {
    fn from(error: VfsError) -> Self {
        Self {
            error,
            left_as: None,
        }
    }
}

impl From<ErrorKind> for Failure {
    fn from(kind: ErrorKind) -> Self {
        VfsError::from(kind).into()
    }
}

/// Gives an item its old name back after it could not get the new one.
fn go_back(fs: &dyn Vfs, dir: &VPath, between: String, old: &str, error: VfsError) -> Failure {
    let result = fs.rename(&dir.child(&between), &dir.child(old), false);
    if let Err(error) = &result {
        log::error!("{old} is now called {between}: {error}");
    }
    let left_as = result.is_err().then_some(between);
    Failure { error, left_as }
}

fn change(fs: &dyn Vfs, dir: &VPath, old: &str, new: &str) -> Outcome {
    if old == new {
        return Ok(());
    }
    if !is_valid(new) {
        return Err(ErrorKind::InvalidName.into());
    }
    match fs.rename(&dir.child(old), &dir.child(new), false) {
        // Where case does not matter, the item seems to be in its own way.
        Err(error)
            if error.kind == ErrorKind::AlreadyExists
                && old.to_lowercase() == new.to_lowercase()
                && !fs.list(dir)?.iter().any(|entry| entry.name == new) =>
        {
            let between = temporary(old);
            fs.rename(&dir.child(old), &dir.child(&between), false)?;
            let result = fs.rename(&dir.child(&between), &dir.child(new), false);
            result.map_err(|error| go_back(fs, dir, between, old, error))
        }
        result => Ok(result?),
    }
}

fn temporary(name: &str) -> String {
    let mut name: String = name.chars().take(40).collect();
    name.push_str(".ferro-rename");
    name
}

/// What happened to one item of many.
pub type Outcome = std::result::Result<(), Failure>;

/// The same with its names, see [`apply`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Renamed {
    pub old: String,
    pub new: String,
    pub result: Outcome,
}

/// Renames many items of a folder, given as pairs of old and new names. New
/// names have to differ from each other, but may be old names of other items.
/// Passing the successful pairs again, swapped, undoes the operation. `done` counts the items
/// that need no more work, whatever happened to them.
pub fn apply(
    fs: &dyn Vfs,
    dir: &VPath,
    pairs: impl IntoIterator<Item = (String, String)>,
    done: &AtomicUsize,
) -> Vec<Renamed> {
    let pairs: Vec<_> = pairs.into_iter().filter(|(old, new)| old != new).collect();
    let mut waiting: HashMap<String, String> = pairs.iter().cloned().collect();
    let mut results = Vec::new();
    let mut tell = |old, new, result| {
        done.fetch_add(1, Ordering::Relaxed);
        results.push(Renamed { old, new, result });
    };
    for (old, _) in pairs {
        // Names that are still taken by another item have to become free first.
        // Since new names are unique, this is a chain or a circle.
        let mut chain = Vec::new();
        let mut next = old.clone();
        while let Some(new) = waiting.remove(&next) {
            chain.push((next, new.clone()));
            next = new;
        }
        let mut parked = None;
        if chain.len() > 1 && next == old {
            let (old, new) = chain.remove(0);
            let between = temporary(&old);
            match change(fs, dir, &old, &between) {
                Ok(()) => parked = Some((between, old, new)),
                result => tell(old, new, result),
            }
        }
        for (old, new) in chain.into_iter().rev() {
            let result = change(fs, dir, &old, &new);
            tell(old, new, result);
        }
        if let Some((between, old, new)) = parked {
            let result = change(fs, dir, &between, &new);
            let result = result.map_err(|failure| {
                // It could have got stuck on the way there.
                let between = failure.left_as.unwrap_or(between);
                go_back(fs, dir, between, &old, failure.error)
            });
            tell(old, new, result);
        }
    }
    results
}

/// Renames items of any folders, given as paths and new names. Returns what
/// happened to each of them, and counts them like [`apply`].
pub fn apply_anywhere(
    fs: &dyn Vfs,
    changes: &[(VPath, String)],
    done: &AtomicUsize,
) -> Vec<Outcome> {
    let stop = Arc::default();
    let view = fs.prepare(Need::Changes, &stop);
    let view = match view.and_then(|()| fs.begin(&stop)) {
        Ok(None) => return apply_in(fs, changes, done),
        Ok(Some(view)) => view,
        Err(error) => return vec![Err(error.into()); changes.len()],
    };
    let mut results = apply_in(&*view, changes, done);
    if let Err(error) = view.sync(&VPath::root()) {
        // Then nothing has happened at all.
        for result in &mut results {
            match result {
                Ok(()) => *result = Err(error.clone().into()),
                Err(failure) => failure.left_as = None,
            }
        }
    }
    results
}

fn apply_in(fs: &dyn Vfs, changes: &[(VPath, String)], done: &AtomicUsize) -> Vec<Outcome> {
    let mut results: Vec<_> = changes.iter().map(|_| Ok(())).collect();
    let mut folders: BTreeMap<VPath, BTreeMap<String, usize>> = BTreeMap::new();
    for (index, (path, _)) in changes.iter().enumerate() {
        match (path.parent(), path.name()) {
            (Some(dir), Some(name)) => {
                let items = folders.entry(dir).or_default();
                items.insert(name.to_owned(), index);
            }
            _ => results[index] = Err(ErrorKind::InvalidName.into()),
        }
    }
    // The paths of what is in a folder are right only until it is renamed, so
    // folders have to wait.
    for (dir, items) in folders.iter().rev() {
        let pairs = items
            .iter()
            .map(|(old, &index)| (old.clone(), changes[index].1.clone()));
        for renamed in apply(fs, dir, pairs, done) {
            results[items[&renamed.old]] = renamed.result;
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferro_vfs::Kind;

    fn renamed(rule: &Rule, name: &str) -> String {
        let entry = Entry {
            modified: Some(1_234_567_890_000),
            ..Entry::new(name, Kind::File)
        };
        let items = [(VPath::new("/photos/Trip"), entry)];
        let rows = preview(rule, &items, &HashSet::new()).unwrap();
        rows[0].new.clone()
    }

    #[test]
    fn templates_are_filled_in() {
        for (name, extension, expected) in [
            ("[N]", "[E]", "IMG 0042.JPG"),
            ("[P] - [N5-]", "[E]", "Trip - 0042.JPG"),
            ("[N1-3][C]", "jpeg", "IMG7.jpeg"),
            ("[N2]", "", "M"),
            ("[N99]x", "[E1]", "x.J"),
            ("[Y]-[M]", "[E]", "2009-02.JPG"),
            ("[[]N] [x] [", "", "[N] [x] ["),
            ("[N3-1]a", "", "a"),
        ] {
            let rule = Rule {
                name: name.into(),
                extension: extension.into(),
                counter_start: 7,
                ..Default::default()
            };
            assert_eq!(renamed(&rule, "IMG 0042.JPG"), expected, "{name}");
        }
    }

    #[test]
    fn text_is_replaced_and_case_changed() {
        let rule = Rule {
            find: "a.".into(),
            replace: "$0".into(),
            ..Default::default()
        };
        assert_eq!(renamed(&rule, "ab a.txt"), "ab $0txt");
        let rule = Rule {
            find: r"(\d+)-(\d+)".into(),
            replace: "$2-$1".into(),
            regex: true,
            ..Default::default()
        };
        assert_eq!(renamed(&rule, "10-20.txt"), "20-10.txt");
        let case = |case| {
            let rule = Rule {
                case,
                ..Default::default()
            };
            renamed(&rule, "it's MY file.TXT")
        };
        assert_eq!(case(Case::Title), "It's My File.txt");
        assert_eq!(case(Case::Upper), "IT'S MY FILE.TXT");
        let broken = Rule {
            find: "(".into(),
            regex: true,
            ..Default::default()
        };
        assert!(preview(&broken, &[], &HashSet::new()).is_err());
    }

    #[test]
    fn problems_are_reported() {
        let [here, elsewhere] = ["/here", "/elsewhere"].map(VPath::new);
        let items = [
            (&here, "a1"),
            (&here, "a2"),
            (&here, "b"),
            (&here, "c"),
            (&elsewhere, "a1"),
            (&elsewhere, "b"),
        ];
        let items = items.map(|(dir, name)| (dir.clone(), Entry::new(name, Kind::File)));
        let others = HashSet::from([here.child("d")]);
        let rule = Rule {
            find: r"^a\d|^c|^b".into(),
            replace: "".into(),
            regex: true,
            name: "[N]".into(),
            ..Default::default()
        };
        let rows = preview(&rule, &items, &others).unwrap();
        assert!(rows.iter().all(|row| row.problem == Some(Problem::Invalid)));
        let rule = Rule {
            find: r"\d".into(),
            regex: true,
            ..Default::default()
        };
        let rows = preview(&rule, &items, &others).unwrap();
        assert_eq!(rows[0].problem, Some(Problem::Duplicate));
        assert_eq!(rows[2].problem, None);
        assert_eq!(rows[4].problem, None, "the same name in another folder");
        let rule = Rule {
            find: "b".into(),
            replace: "d".into(),
            ..Default::default()
        };
        let rows = preview(&rule, &items, &others).unwrap();
        assert_eq!(rows[2].problem, Some(Problem::Exists));
        assert_eq!(rows[5].problem, None);
    }
}
