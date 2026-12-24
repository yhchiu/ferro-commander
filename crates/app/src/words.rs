//! Looks for words in a text and puts others in their place.

use ferro_core::pattern;
use regex::{Captures, Regex, RegexBuilder};
use std::{borrow::Cow, ops::Range};

pub struct Words {
    regex: Regex,
    is_regex: bool,
}

impl Words {
    /// Fails with the reason if a regular expression is not valid. In one, `^` and `$` stand
    /// for the start and the end of a line.
    pub fn new(words: &str, match_case: bool, is_regex: bool) -> Result<Self, String> {
        let pattern = match is_regex {
            true => Cow::from(words),
            false => regex::escape(words).into(),
        };
        let regex = RegexBuilder::new(&pattern)
            .case_insensitive(!match_case)
            .multi_line(true)
            .crlf(true)
            .size_limit(100 << 20)
            .build();
        let regex = regex.map_err(|error| pattern::reason(&error))?;
        Ok(Self { regex, is_regex })
    }

    /// The first place that begins at `from` or later, or, backwards, the last one that
    /// begins before it. Goes on at the other end. Places without any characters do not
    /// count, because nobody can see them.
    pub fn find(&self, text: &str, from: usize, backwards: bool) -> Option<Range<usize>> {
        let (before, after) = (0..from, from..usize::MAX);
        if backwards {
            let last = self.last(text, before);
            last.or_else(|| self.last(text, after))
        } else {
            let first = self.first(text, after);
            first.or_else(|| self.first(text, before))
        }
    }

    /// The first place that begins in a part of a text.
    pub fn first(&self, text: &str, part: Range<usize>) -> Option<Range<usize>> {
        let mut at = part.start;
        while let Some(found) = text.get(at..).and_then(|_| self.regex.find_at(text, at)) {
            if found.start() >= part.end {
                return None;
            }
            if !found.is_empty() {
                return Some(found.range());
            }
            if found.end() == text.len() {
                return None;
            }
            at = text.ceil_char_boundary(found.end() + 1);
        }
        None
    }

    /// The last one.
    pub fn last(&self, text: &str, part: Range<usize>) -> Option<Range<usize>> {
        let places = self.regex.find_iter(text).map(|found| found.range());
        places
            .take_while(|place| place.start < part.end)
            .filter(|place| place.start >= part.start && !place.is_empty())
            .last()
    }

    /// What to put in the place of these characters, if they are what is looked for.
    pub fn replacement(&self, text: &str, place: Range<usize>, by: &str) -> Option<String> {
        let captures = self.regex.captures_at(text, place.start)?;
        let is_same = captures.get(0)?.range() == place;
        is_same.then(|| self.expand(&captures, &self.prepare(by)))
    }

    /// Puts something else in all places. Returns the new text and how many places there
    /// were.
    pub fn replace_all(&self, text: &str, by: &str) -> (String, usize) {
        let mut count = 0;
        let by = self.prepare(by);
        let expand = |captures: &Captures| {
            count += 1;
            self.expand(captures, &by)
        };
        let text = self.regex.replace_all(text, expand).into_owned();
        (text, count)
    }

    /// With a regular expression, `\n` and `\t` are the characters that cannot be typed.
    fn prepare<'a>(&self, by: &'a str) -> Cow<'a, str> {
        if !self.is_regex || !by.contains('\\') {
            return by.into();
        }
        let mut text = String::new();
        let mut characters = by.chars();
        while let Some(character) = characters.next() {
            if character != '\\' {
                text.push(character);
                continue;
            }
            match characters.next() {
                Some('n') => text.push('\n'),
                Some('t') => text.push('\t'),
                Some(other) => text.push(other),
                None => text.push('\\'),
            }
        }
        text.into()
    }

    /// With a regular expression, `$1` is what the first group has found.
    fn expand(&self, captures: &Captures, by: &str) -> String {
        if !self.is_regex {
            return by.to_owned();
        }
        let mut text = String::new();
        captures.expand(by, &mut text);
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(words: &str) -> Words {
        Words::new(words, false, false).unwrap()
    }

    fn regex(text: &str) -> Words {
        Words::new(text, true, true).unwrap()
    }

    #[test]
    fn words_are_found_in_both_directions() {
        let text = "Eins zwei EINS drei";
        let find = |from, backwards| words("eins").find(text, from, backwards);
        assert_eq!(find(0, false), Some(0..4));
        assert_eq!(find(4, false), Some(10..14));
        assert_eq!(find(14, false), Some(0..4));
        assert_eq!(find(10, true), Some(0..4));
        assert_eq!(find(0, true), Some(10..14));
        assert_eq!(find(text.len(), true), Some(10..14));
        assert_eq!(words("文").find("中文字", 0, false), Some(3..6));
        assert_eq!(words("ab").find("a", 0, false), None);
        assert_eq!(words("a").find("", 0, true), None);
        let exact = Words::new("EINS", true, false).unwrap();
        assert_eq!(exact.find(text, 0, false), Some(10..14));
    }

    #[test]
    fn regular_expressions_find_words() {
        let text = "a 1\nbb 22\n\n中 3";
        assert_eq!(regex("[0-9]+$").find(text, 3, false), Some(7..9));
        assert_eq!(regex("^\\w+").find(text, 1, false), Some(4..6));
        assert_eq!(regex("^\\w+").find(text, 0, true), Some(11..14));
        // Something is found, but it is empty.
        assert_eq!(regex("x*").find(text, 0, false), None);
        assert_eq!(regex("x*").find(text, 5, true), None);
        assert!(Words::new("(", true, true).is_err());
        assert_eq!(words("(").find("a(", 0, false), Some(1..2));
    }

    #[test]
    fn words_are_replaced() {
        let text = "One one two";
        assert_eq!(
            words("one").replacement(text, 4..7, "$1\\n"),
            Some("$1\\n".into())
        );
        assert_eq!(words("one").replacement(text, 4..6, "x"), None);
        assert_eq!(words("two").replacement(text, 0..3, "x"), None);
        assert_eq!(words("ONE").replace_all(text, "1"), ("1 1 two".into(), 2));
        assert_eq!(words("x").replace_all(text, "1"), (text.into(), 0));
    }

    #[test]
    fn replacements_use_what_was_found() {
        let text = "b=1\na=2";
        let pairs = regex(r"(\w)=(\d)");
        assert_eq!(pairs.replacement(text, 4..7, "$2-$1"), Some("2-a".into()));
        assert_eq!(
            pairs.replace_all(text, r"$1\t$2\n\\").0,
            "b\t1\n\\\na\t2\n\\"
        );
        // Something can be added to each line.
        assert_eq!(
            regex("^").replace_all(text, "- "),
            ("- b=1\n- a=2".into(), 2)
        );
        assert_eq!(regex("\n").replace_all(text, ""), ("b=1a=2".into(), 1));
    }
}
