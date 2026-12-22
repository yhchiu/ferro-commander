//! Patterns for file names.

/// Tells which names a pattern such as `*.jpg;*.png|*-small.*` matches.
///
/// `*` stands for any text and `?` for one character. Several alternatives are
/// separated by `;`, and what follows `|` is excluded. An alternative without
/// `*` and `?` matches names that contain it. Case does not matter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pattern {
    include: Vec<Vec<char>>,
    exclude: Vec<Vec<char>>,
}

impl Pattern {
    pub fn new(text: &str) -> Self {
        let (include, exclude) = text.split_once('|').unwrap_or((text, ""));
        Self {
            include: alternatives(include),
            exclude: alternatives(exclude),
        }
    }

    pub fn matches(&self, name: &str) -> bool {
        let name: Vec<char> = fold(name);
        let any = |masks: &[Vec<char>]| masks.iter().any(|mask| matches(mask, &name));
        (self.include.is_empty() || any(&self.include)) && !any(&self.exclude)
    }
}

fn fold(text: &str) -> Vec<char> {
    text.chars().flat_map(char::to_lowercase).collect()
}

fn alternatives(text: &str) -> Vec<Vec<char>> {
    text.split(';')
        .map(str::trim)
        .filter(|mask| !mask.is_empty())
        .map(|mask| {
            // On Windows `*.*` has always meant every file.
            if mask == "*.*" {
                vec!['*']
            } else if mask.contains(['*', '?']) {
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
}
