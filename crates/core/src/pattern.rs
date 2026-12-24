//! Patterns for file names.

use regex::{Regex, RegexBuilder};

/// Tells which names a pattern such as `*.jpg;*.png|*-small.*` matches.
///
/// `*` stands for any text and `?` for one character. Several alternatives are
/// separated by `;`, and what follows `|` is excluded. An alternative without
/// `*` and `?` matches names that contain it. Case does not matter.
#[derive(Debug, Clone, Default)]
pub struct Pattern {
    include: Vec<Vec<char>>,
    exclude: Vec<Vec<char>>,
    /// Takes the place of everything else.
    regex: Option<Regex>,
}

impl Pattern {
    pub fn new(text: &str) -> Self {
        let (include, exclude) = text.split_once('|').unwrap_or((text, ""));
        Self {
            include: alternatives(include, true),
            exclude: alternatives(exclude, true),
            regex: None,
        }
    }

    /// A regular expression that matches some part of a name. Fails with the
    /// reason if it is not valid.
    pub fn regex(text: &str) -> Result<Self, String> {
        let regex = RegexBuilder::new(text).case_insensitive(true).build();
        let regex = regex.map_err(|error| reason(&error))?;
        Ok(Self {
            regex: (!text.is_empty()).then_some(regex),
            ..Self::default()
        })
    }

    pub fn matches(&self, name: &str) -> bool {
        if let Some(regex) = &self.regex {
            return regex.is_match(name);
        }
        let name: Vec<char> = fold(name);
        let any = |masks: &[Vec<char>]| masks.iter().any(|mask| matches(mask, &name));
        (self.include.is_empty() || any(&self.include)) && !any(&self.exclude)
    }

    /// Whether this is one of the names after `|`.
    pub fn excludes(&self, name: &str) -> bool {
        let name = fold(name);
        self.exclude.iter().any(|mask| matches(mask, &name))
    }
}

/// What is wrong with a regular expression, in one line. The library also draws
/// where the mistake is.
pub(crate) fn reason(error: &regex::Error) -> String {
    let error = error.to_string();
    let last = error.lines().last().unwrap_or_default();
    last.strip_prefix("error: ").unwrap_or(last).to_owned()
}

/// Names separated by `;`, in which `*` and `?` stand for something.
#[derive(Debug, Clone, Default)]
pub struct Names(Vec<Vec<char>>);

impl Names {
    pub fn new(text: &str) -> Self {
        Self(alternatives(text, false))
    }

    /// Whether this is one of the names. Case does not matter.
    pub fn have(&self, name: &str) -> bool {
        let name = fold(name);
        self.0.iter().any(|mask| matches(mask, &name))
    }
}

fn fold(text: &str) -> Vec<char> {
    text.chars().flat_map(char::to_lowercase).collect()
}

/// `partly` is whether names without `*` and `?` are parts of names.
fn alternatives(text: &str, partly: bool) -> Vec<Vec<char>> {
    text.split(';')
        .map(str::trim)
        .filter(|mask| !mask.is_empty())
        .map(|mask| {
            // On Windows `*.*` has always meant every file.
            if mask == "*.*" {
                vec!['*']
            } else if mask.contains(['*', '?']) || !partly {
                fold(mask)
            } else {
                fold(&format!("*{mask}*"))
            }
        })
        .collect()
}

fn matches(mask: &[char], name: &[char]) -> bool {
    let (mut m, mut n) = (0, 0);
    // Where to continue if the text for the last `*` turns out too short.
    let mut retry = None;
    while n < name.len() {
        match mask.get(m) {
            Some('*') => {
                retry = Some((m, n));
                m += 1;
            }
            Some(&c) if c == '?' || c == name[n] => {
                m += 1;
                n += 1;
            }
            _ => match retry {
                Some((star, start)) => {
                    retry = Some((star, start + 1));
                    m = star + 1;
                    n = start + 1;
                }
                None => return false,
            },
        }
    }
    mask[m..].iter().all(|&c| c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_match() {
        for (pattern, name, expected) in [
            ("", "anything", true),
            ("*.jpg", "Photo.JPG", true),
            ("*.jpg", "photo.jpg.txt", false),
            ("*.jpg; *.png", "a.png", true),
            ("*.jpg|*small*", "a-small.jpg", false),
            ("|*.tmp", "a.txt", true),
            ("|*.tmp", "a.tmp", false),
            ("a?c", "abc", true),
            ("a?c", "ac", false),
            ("report", "Annual Report 2024.pdf", true),
            ("*.*", "Makefile", true),
            ("*ab*ab", "abab ab ab", true),
            ("*ab*ab", "ab", false),
            ("報告*", "報告書.odt", true),
        ] {
            let matched = Pattern::new(pattern).matches(name);
            assert_eq!(matched, expected, "{pattern:?} on {name:?}");
        }
    }

    #[test]
    fn regular_expressions_match_names() {
        let pattern = Pattern::regex(r"^IMG_\d{4}\.").unwrap();
        assert!(pattern.matches("img_0042.jpg") && !pattern.matches("my IMG_0042.jpg"));
        assert!(Pattern::regex("").unwrap().matches("anything"));
        assert_eq!(Pattern::regex("(").unwrap_err(), "unclosed group");
    }

    #[test]
    fn names_have_to_be_complete() {
        let names = Names::new(".git; node_modules ;*.cache");
        assert!(names.have(".git") && names.have("Node_Modules") && names.have("a.cache"));
        assert!(!names.have(".github") && !names.have("my node_modules"));
        assert!(!Names::new("").have("anything"));
    }
}
