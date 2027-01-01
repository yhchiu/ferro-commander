//! Files with subtitles that belong to a film.
//!
//! Players look for them next to the film, but there is no folder behind an address.

use super::is_playable;
use ferro_vfs::Entry;

/// A player reads all of them before it begins.
const MOST: usize = 8;

/// Name without the ending, and the ending.
fn divide(name: &str) -> (String, String) {
    let name = name.to_lowercase();
    match name.rsplit_once('.') {
        Some((stem, ending)) => (stem.to_owned(), ending.to_owned()),
        None => (name, String::new()),
    }
}

/// Whether a file belongs to one with this name, such as `film.zh-TW` to `film`.
fn belongs(stem: &str, to: &str) -> bool {
    let rest = stem.strip_prefix(to);
    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// The subtitles for a film out of the files in its folder, the best ones first.
pub fn find<'a>(film: &str, folder: impl Iterator<Item = &'a Entry>) -> Vec<Entry> {
    let (film, _) = divide(film);
    let mut found = Vec::new();
    let mut longer = Vec::new();
    // They belong to a `sub` that is made of pictures. No player can ask for that one, because
    // it has another address.
    let mut lists = Vec::new();
    for entry in folder.filter(|entry| !entry.kind.is_dir_like()) {
        let (stem, ending) = divide(&entry.name);
        if !belongs(&stem, &film) {
            continue;
        }
        match &*ending {
            "srt" | "ass" | "ssa" | "vtt" | "sub" if entry.size > 0 => {
                found.push((stem, ending, entry));
            }
            "idx" => lists.push(stem),
            // `film.part2` may be another film next to `film`.
            _ if is_playable(&entry.name) && stem != film => longer.push(stem),
            _ => {}
        }
    }
    found.retain(|(stem, ending, _)| {
        let is_of_another = longer.iter().any(|other| belongs(stem, other));
        !is_of_another && !(ending == "sub" && lists.contains(stem))
    });
    found.sort_by(|(a, _, first), (b, _, second)| {
        let key = |stem: &str| stem.len() > film.len();
        (key(a), &first.name).cmp(&(key(b), &second.name))
    });
    let found = found.into_iter().take(MOST);
    found.map(|(_, _, entry)| entry.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferro_vfs::Kind;

    fn find_in(film: &str, folder: &[&str]) -> Vec<String> {
        let entry = |name: &&str| Entry {
            size: 1,
            ..Entry::new(
                name.trim_end_matches('/'),
                match name.ends_with('/') {
                    true => Kind::Dir,
                    false => Kind::File,
                },
            )
        };
        let folder: Vec<_> = folder.iter().map(entry).collect();
        let found = find(film, folder.iter());
        found.into_iter().map(|entry| entry.name).collect()
    }

    #[test]
    fn subtitles_have_the_name_of_the_film() {
        let folder = [
            "film.zh-TW.srt",
            "FILM.SRT",
            "film.en.forced.ass",
            "film.vtt",
            "film.txt",
            "film.mkv",
            "film 2.srt",
            "films.srt",
            "srt",
            "other.srt",
            "film.srt/",
        ];
        assert_eq!(
            find_in("Film.mkv", &folder),
            [
                "FILM.SRT",
                "film.vtt",
                "film.en.forced.ass",
                "film.zh-TW.srt"
            ]
        );
        assert_eq!(find_in("nothing.mkv", &folder), [""; 0]);
        assert_eq!(find_in("film", &[]), [""; 0]);
    }

    #[test]
    fn films_with_a_longer_name_keep_theirs() {
        let folder = [
            "a.mkv",
            "a.b.mkv",
            "a.srt",
            "a.b.srt",
            "a.b.en.srt",
            "a.c.srt",
        ];
        assert_eq!(find_in("a.mkv", &folder), ["a.srt", "a.c.srt"]);
        assert_eq!(find_in("a.b.mkv", &folder), ["a.b.srt", "a.b.en.srt"]);
    }

    #[test]
    fn pictures_need_two_files() {
        let folder = ["a.mkv", "a.idx", "a.sub", "a.en.sub"];
        assert_eq!(find_in("a.mkv", &folder), ["a.en.sub"]);
    }

    #[test]
    fn nobody_waits_for_hundreds_of_them() {
        let names: Vec<_> = (0..99).map(|number| format!("a.{number:02}.srt")).collect();
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        assert_eq!(find_in("a.mkv", &names), names[..MOST]);
    }
}
