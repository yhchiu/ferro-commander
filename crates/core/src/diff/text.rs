//! Texts side by side.

use crate::sync::{Pair, Side};
use imara_diff::{Algorithm, Diff, IndentHeuristic, IndentLevel, InternedInput};
use std::{borrow::Cow, ops::Range, sync::Arc};

/// A line without its end. Both texts share it if it goes from one to the other.
pub type Line = Arc<str>;

/// Divides a text into lines. If it ends with a line end, an empty line follows, so that
/// joining them gives the same text.
pub fn to_lines(text: &str) -> Vec<Line> {
    text.split('\n').map(Line::from).collect()
}

/// What makes no difference.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    pub ignore_case: bool,
    pub ignore_space: bool,
}

impl Options {
    /// The part of a text that counts.
    pub(super) fn reduce(self, text: &str) -> Cow<'_, str> {
        let mut text = Cow::Borrowed(text);
        if self.ignore_space && text.contains(char::is_whitespace) {
            text = Cow::Owned(text.split_whitespace().collect());
        }
        if self.ignore_case && !text.chars().all(char::is_lowercase) {
            text = Cow::Owned(text.to_lowercase());
        }
        text
    }
}

/// Lines that are different, with equal lines or nothing around them. One side can be
/// empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    pub lines: Pair<Range<usize>>,
}

impl Hunk {
    /// Rows that it takes when both sides are shown next to each other.
    fn height(&self) -> usize {
        self.lines.left.len().max(self.lines.right.len())
    }
}

/// One row of both texts side by side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    /// Numbers of the lines, from 0. A side has none where the other one has more.
    pub lines: Pair<Option<usize>>,
    /// The hunk that the row belongs to.
    pub hunk: Option<usize>,
}

/// Two texts, and how they differ.
#[derive(Clone)]
pub struct Texts {
    lines: Pair<Vec<Line>>,
    options: Options,
    hunks: Vec<Hunk>,
    /// The first row of every hunk.
    rows: Vec<usize>,
}

impl Texts {
    pub fn new(lines: Pair<Vec<Line>>, options: Options) -> Self {
        let mut texts = Self {
            lines,
            options,
            hunks: Vec::new(),
            rows: Vec::new(),
        };
        texts.compare();
        texts
    }

    pub fn lines(&self, side: Side) -> &[Line] {
        &self.lines[side]
    }

    pub fn options(&self) -> Options {
        self.options
    }

    pub fn set_options(&mut self, options: Options) {
        self.options = options;
        self.compare();
    }

    pub fn hunks(&self) -> &[Hunk] {
        &self.hunks
    }

    fn compare(&mut self) {
        let mut input = InternedInput::default();
        let options = self.options;
        input.update_before(self.lines.left.iter().map(|line| options.reduce(line)));
        input.update_after(self.lines.right.iter().map(|line| options.reduce(line)));
        let mut diff = Diff::compute(Algorithm::Histogram, &input);
        // Puts the limits of a hunk where people expect them, such as at empty lines.
        let indent = |token| IndentLevel::for_ascii_line(input.interner[token].bytes(), 4);
        diff.postprocess_with_heuristic(&input, IndentHeuristic::new(indent));
        let range = |lines: Range<u32>| lines.start as usize..lines.end as usize;
        self.hunks = diff
            .hunks()
            .map(|hunk| Hunk {
                lines: Pair {
                    left: range(hunk.before),
                    right: range(hunk.after),
                },
            })
            .collect();
        self.arrange();
    }

    fn arrange(&mut self) {
        // How many rows more there are than lines on the left.
        let mut more = 0;
        let rows = self.hunks.iter().map(|hunk| {
            let row = hunk.lines.left.start + more;
            more += hunk.height() - hunk.lines.left.len();
            row
        });
        self.rows = rows.collect();
    }

    /// Rows of both texts side by side.
    pub fn row_count(&self) -> usize {
        match (self.hunks.last(), self.rows.last()) {
            (Some(hunk), Some(row)) => {
                let rest = self.lines.left.len() - hunk.lines.left.end;
                row + hunk.height() + rest
            }
            _ => self.lines.left.len(),
        }
    }

    pub fn row(&self, index: usize) -> Row {
        // The last hunk that starts here or before.
        let next = self.rows.partition_point(|&row| row <= index);
        let Some(at) = next.checked_sub(1) else {
            return Row {
                lines: Pair {
                    left: Some(index),
                    right: Some(index),
                },
                hunk: None,
            };
        };
        let (hunk, offset) = (&self.hunks[at], index - self.rows[at]);
        let line = |lines: &Range<usize>| match offset.checked_sub(hunk.height()) {
            Some(offset) => Some(lines.end + offset),
            None => (lines.start + offset < lines.end).then_some(lines.start + offset),
        };
        Row {
            lines: Pair {
                left: line(&hunk.lines.left),
                right: line(&hunk.lines.right),
            },
            hunk: (offset < hunk.height()).then_some(at),
        }
    }

    /// The rows of a hunk.
    pub fn rows_of(&self, hunk: usize) -> Range<usize> {
        let first = self.rows[hunk];
        first..first + self.hunks[hunk].height()
    }

    /// The row that a line is in.
    pub fn row_of(&self, side: Side, line: usize) -> usize {
        let next = self
            .hunks
            .partition_point(|hunk| hunk.lines[side].start <= line);
        let Some(at) = next.checked_sub(1) else {
            return line;
        };
        let (lines, row) = (&self.hunks[at].lines[side], self.rows[at]);
        match line.checked_sub(lines.end) {
            Some(offset) => row + self.hunks[at].height() + offset,
            None => row + line - lines.start,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(left: &str, right: &str, options: Options) -> Texts {
        let lines = Pair {
            left: to_lines(left),
            right: to_lines(right),
        };
        Texts::new(lines, options)
    }

    /// Both sides row by row: "left|right", with a star in front of differences.
    fn show(texts: &Texts) -> Vec<String> {
        let rows = (0..texts.row_count()).map(|index| {
            let row = texts.row(index);
            let text = |side| match row.lines[side] {
                Some(line) => &*texts.lines(side)[line],
                None => "-",
            };
            for side in Side::BOTH {
                if let Some(line) = row.lines[side] {
                    assert_eq!(texts.row_of(side, line), index);
                }
            }
            let is_in = |hunk| texts.rows_of(hunk).contains(&index);
            assert!(row.hunk.is_none_or(is_in));
            let mark = if row.hunk.is_some() { "*" } else { "" };
            format!("{mark}{}|{}", text(Side::Left), text(Side::Right))
        });
        rows.collect()
    }

    fn compare(left: &str, right: &str) -> Vec<String> {
        show(&texts(left, right, Options::default()))
    }

    #[test]
    fn lines_stand_next_to_each_other() {
        let rows = compare("a\nb\nc\nd\ne", "a\nB\nc\nnew\nd\nmore");
        assert_eq!(rows, ["a|a", "*b|B", "c|c", "*-|new", "d|d", "*e|more"]);
        assert_eq!(compare("a\nb\nc", "c"), ["*a|-", "*b|-", "c|c"]);
        assert_eq!(compare("c", "a\nb\nc"), ["*-|a", "*-|b", "c|c"]);
        assert_eq!(
            compare("1\n2\n3\nx", "4\nx\n5\n6"),
            ["*1|4", "*2|-", "*3|-", "x|x", "*-|5", "*-|6"]
        );
    }

    #[test]
    fn a_missing_line_end_is_a_difference() {
        assert_eq!(compare("a\n", "a"), ["a|a", "*|-"]);
        assert_eq!(compare("", ""), ["|"]);
        assert_eq!(compare("", "a\n"), ["*-|a", "|"]);
    }

    #[test]
    fn some_differences_can_be_ignored() {
        let (left, right) = ("One  two\n\tthree\nfour", "one two\nthree \nfive");
        let all = |ignore_case, ignore_space| {
            let options = Options {
                ignore_case,
                ignore_space,
            };
            texts(left, right, options).hunks().len()
        };
        assert_eq!(all(false, false), 1);
        assert_eq!(all(true, true), 1);
        let options = Options {
            ignore_case: true,
            ignore_space: true,
        };
        let mut texts = texts(left, right, options);
        let rows = ["One  two|one two", "\tthree|three ", "*four|five"];
        assert_eq!(show(&texts), rows);
        texts.set_options(Options::default());
        assert!(show(&texts).iter().all(|row| row.starts_with('*')));
    }

    #[test]
    fn large_texts_are_compared_in_a_moment() {
        let line = |number: usize| format!("line {number} of a long text with some words in it");
        let left: Vec<_> = (0..100_000).map(line).collect();
        let mut right = left.clone();
        right.remove(80_000);
        right.insert(100, "new".to_owned());
        right[50_000] = "changed".to_owned();
        let start = std::time::Instant::now();
        let similar = texts(&left.join("\n"), &right.join("\n"), Options::default());
        assert_eq!(similar.hunks().len(), 3);
        assert_eq!(similar.row_count(), 100_001);
        // Nothing in common, and many equal lines in another order.
        let other: Vec<_> = (0..100_000).map(|number| format!("{number}")).collect();
        let different = texts(&left.join("\n"), &other.join("\n"), Options::default());
        assert_eq!(different.hunks().len(), 1);
        let mixed = |step: usize| {
            let lines = (0..70_000).map(|number| ((number * step) % 1009).to_string());
            lines.collect::<Vec<_>>().join("\n")
        };
        texts(&mixed(7), &mixed(13), Options::default());
        // Generous, because this also runs without optimisation on busy computers.
        assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
    }
}
