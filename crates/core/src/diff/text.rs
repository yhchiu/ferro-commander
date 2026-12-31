//! Texts side by side.

use super::parts::{PART, Part, Wanted, compare};
use crate::sync::{Pair, Side};
use std::{
    borrow::Cow,
    hash::{BuildHasher, RandomState},
    ops::Range,
    sync::Arc,
};

/// A line without its end. Both texts share it if it goes from one to the other.
pub type Line = Arc<str>;

/// Divides a text into lines. If it ends with a line end, an empty line follows, so that
/// joining them gives the same text.
pub fn to_lines(text: &str) -> Vec<Line> {
    /// Texts with millions of lines have short ones, most of which were there before.
    const SHORT: usize = 32;
    const KNOWN: usize = 1 << 12;
    let hasher = RandomState::new();
    let mut known: Vec<Option<Line>> = vec![None; KNOWN];
    let lines = text.split('\n').map(|line| {
        if line.len() > SHORT {
            return Line::from(line);
        }
        let known = &mut known[hasher.hash_one(line) as usize % KNOWN];
        match known.as_ref().filter(|known| ***known == *line) {
            Some(known) => known.clone(),
            None => known.insert(line.into()).clone(),
        }
    });
    lines.collect()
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

/// Hunks that were copied to one side at once.
#[derive(Debug, Clone)]
struct Step {
    number: u64,
    to: Side,
    /// What there was before, beginning with the hunk at this place among all of them.
    first: usize,
    hunks: Vec<Hunk>,
    /// The hunks were found with these.
    options: Options,
    /// The lines on the side that was changed, for each hunk.
    old: Vec<Vec<Line>>,
    new: Vec<Vec<Line>>,
}

/// Two texts, how they differ, and what was copied from one to the other.
#[derive(Clone)]
pub struct Texts {
    /// These change only after everything is compared.
    lines: Arc<Pair<Vec<Line>>>,
    options: Options,
    /// How many lines of both texts are compared.
    compared: Pair<usize>,
    /// Whether some of them were only compared with the line next to them.
    is_rough: bool,
    hunks: Vec<Hunk>,
    /// The first row of every hunk.
    rows: Vec<usize>,
    done: Vec<Step>,
    undone: Vec<Step>,
    /// How many steps there ever were.
    steps: u64,
    /// The last step in what is on the disk.
    saved: Pair<u64>,
}

impl Texts {
    pub fn new(lines: Pair<Vec<Line>>, options: Options) -> Self {
        let mut texts = Self::uncompared(lines, options);
        texts.compare();
        texts
    }

    /// Nothing is compared yet. Someone else has to do that and tell the results to
    /// [`Texts::add`].
    pub fn uncompared(lines: Pair<Vec<Line>>, options: Options) -> Self {
        Self {
            lines: Arc::new(lines),
            options,
            compared: Pair::default(),
            is_rough: false,
            hunks: Vec::new(),
            rows: Vec::new(),
            done: Vec::new(),
            undone: Vec::new(),
            steps: 0,
            saved: Pair::default(),
        }
    }

    /// Both texts, for someone who compares them.
    pub fn share(&self) -> Arc<Pair<Vec<Line>>> {
        self.lines.clone()
    }

    pub fn lines(&self, side: Side) -> &[Line] {
        &self.lines[side]
    }

    pub fn options(&self) -> Options {
        self.options
    }

    /// Forgets all differences. They have to come from someone else again.
    pub fn start_again(&mut self, options: Options) {
        self.options = options;
        self.compared = Pair::default();
        self.is_rough = false;
        self.hunks.clear();
        self.rows.clear();
    }

    /// Whether all lines are compared. Nothing can be copied before that.
    pub fn is_complete(&self) -> bool {
        Side::BOTH
            .iter()
            .all(|&side| self.compared[side] == self.lines[side].len())
    }

    pub fn is_rough(&self) -> bool {
        self.is_rough
    }

    /// How much is compared, from 0 to 1.
    pub fn progress(&self) -> f32 {
        let sum = |count: &dyn Fn(Side) -> usize| Side::BOTH.into_iter().map(count).sum::<usize>();
        let all = sum(&|side| self.lines[side].len());
        sum(&|side| self.compared[side]) as f32 / all.max(1) as f32
    }

    /// Nothing more is found out. What nobody has compared counts as different.
    pub fn give_up(&mut self) {
        if !self.is_complete() {
            let until = Pair::of(|side| self.lines[side].len());
            let lines = Pair::of(|side| self.compared[side]..until[side]);
            self.add(Part {
                hunks: vec![Hunk { lines }],
                until,
                is_rough: true,
            });
        }
    }

    /// Takes over what somebody has found out about the next lines.
    pub fn add(&mut self, part: Part) {
        for hunk in part.hunks {
            match self.hunks.last_mut() {
                // One part ended in the middle of a difference.
                Some(last)
                    if Side::BOTH
                        .iter()
                        .all(|&side| last.lines[side].end == hunk.lines[side].start) =>
                {
                    last.lines = Pair::of(|side| last.lines[side].start..hunk.lines[side].end);
                }
                last => {
                    let more = last.map_or(0, |last| {
                        self.rows[self.rows.len() - 1] + last.height() - last.lines.left.end
                    });
                    self.rows.push(hunk.lines.left.start + more);
                    self.hunks.push(hunk);
                }
            }
        }
        self.compared = part.until;
        self.is_rough |= part.is_rough;
    }

    pub fn hunks(&self) -> &[Hunk] {
        &self.hunks
    }

    /// Finds all differences at once.
    fn compare(&mut self) {
        self.start_again(self.options);
        let lines = self.share();
        compare(&lines, self.options, &mut |part| {
            self.add(part);
            Wanted::More
        });
    }

    /// The same after a change, unless that takes long. Then it is up to someone else.
    fn compare_again(&mut self) {
        match Side::BOTH
            .iter()
            .all(|&side| self.lines[side].len() <= PART)
        {
            true => self.compare(),
            false => self.start_again(self.options),
        }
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

    /// Makes a hunk on this side the same as on the other one. `adapt` gets each line that
    /// is copied.
    pub fn copy(&mut self, hunk: usize, to: Side, adapt: impl Fn(&Line) -> Line) {
        self.copy_hunks(hunk..hunk + 1, to, adapt);
    }

    /// The same for all hunks, as one step.
    pub fn copy_all(&mut self, to: Side, adapt: impl Fn(&Line) -> Line) {
        self.copy_hunks(0..self.hunks.len(), to, adapt);
    }

    fn copy_hunks(&mut self, hunks: Range<usize>, to: Side, adapt: impl Fn(&Line) -> Line) {
        let first = hunks.start;
        let Some(hunks) = self.hunks.get(hunks).filter(|hunks| !hunks.is_empty()) else {
            return;
        };
        let lines = |hunk: &Hunk, side: Side| &self.lines[side][hunk.lines[side].clone()];
        let new = |hunk: &Hunk| lines(hunk, to.other()).iter().map(&adapt).collect();
        self.steps += 1;
        let step = Step {
            number: self.steps,
            to,
            first,
            hunks: hunks.to_vec(),
            options: self.options,
            old: hunks.iter().map(|hunk| lines(hunk, to).to_vec()).collect(),
            new: hunks.iter().map(new).collect(),
        };
        self.undone.clear();
        self.apply(step);
    }

    fn apply(&mut self, step: Step) {
        let places = step.hunks.iter().map(|hunk| hunk.lines[step.to].clone());
        replace(
            &mut Arc::make_mut(&mut self.lines)[step.to],
            places,
            &step.new,
        );
        if step.options == self.options {
            self.hunks.drain(step.first..step.first + step.hunks.len());
            self.shift(&step, &step.old, &step.new);
            self.arrange();
        } else {
            self.compare_again();
        }
        self.done.push(step);
    }

    /// Takes back the last step. Returns the first hunk that is there again, if it is known.
    pub fn undo(&mut self) -> Option<usize> {
        let step = self.done.pop()?;
        let mut at = step.hunks[0].lines[step.to].start;
        let mut end = at;
        let places = step.hunks.iter().zip(&step.new).map(|(hunk, new)| {
            // The equal lines in between are the same as before.
            at += hunk.lines[step.to].start - end;
            end = hunk.lines[step.to].end;
            let place = at..at + new.len();
            at = place.end;
            place
        });
        replace(
            &mut Arc::make_mut(&mut self.lines)[step.to],
            places,
            &step.old,
        );
        let is_known = step.options == self.options;
        if is_known {
            self.shift(&step, &step.new, &step.old);
            let hunks = step.hunks.iter().cloned();
            self.hunks.splice(step.first..step.first, hunks);
            self.arrange();
        } else {
            self.compare_again();
        }
        let first = step.first;
        self.undone.push(step);
        is_known.then_some(first)
    }

    pub fn redo(&mut self) {
        if let Some(step) = self.undone.pop() {
            self.apply(step);
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.done.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }

    /// Moves the hunks from the place of a step on, if there were as many lines as in
    /// `before` and there are as many as in `after`. Everything stays compared.
    fn shift(&mut self, step: &Step, before: &[Vec<Line>], after: &[Vec<Line>]) {
        let count = |lines: &[Vec<Line>]| lines.iter().map(Vec::len).sum::<usize>();
        let (before, after) = (count(before), count(after));
        for hunk in &mut self.hunks[step.first..] {
            let lines = &mut hunk.lines[step.to];
            *lines = lines.start + after - before..lines.end + after - before;
        }
        self.compared = Pair::of(|side| self.lines[side].len());
    }

    /// What a side is like now, for [`Texts::set_saved`].
    pub fn state(&self, side: Side) -> u64 {
        let step = self.done.iter().rev().find(|step| step.to == side);
        step.map_or(0, |step| step.number)
    }

    /// Remembers that a side was written to the disk when it was in this state.
    pub fn set_saved(&mut self, side: Side, state: u64) {
        self.saved[side] = state;
    }

    /// Whether a side is different from what is on the disk.
    pub fn is_changed(&self, side: Side) -> bool {
        self.state(side) != self.saved[side]
    }

    /// Rows of both texts side by side, as far as they are compared.
    pub fn row_count(&self) -> usize {
        match (self.hunks.last(), self.rows.last()) {
            (Some(hunk), Some(row)) => {
                let rest = self.compared.left - hunk.lines.left.end;
                row + hunk.height() + rest
            }
            _ => self.compared.left,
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

/// Puts other lines in several places, which are in their order.
fn replace(lines: &mut Vec<Line>, places: impl Iterator<Item = Range<usize>>, new: &[Vec<Line>]) {
    // Everything moves once, however many places there are.
    let mut old = std::mem::take(lines).into_iter();
    let mut at = 0;
    for (place, new) in places.zip(new) {
        lines.extend(old.by_ref().take(place.start - at));
        lines.extend(new.iter().cloned());
        old.by_ref().take(place.len()).for_each(drop);
        at = place.end;
    }
    lines.extend(old);
}

#[cfg(test)]
mod tests {
    use super::{super::parts::compare_with, *};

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
        texts.start_again(Options::default());
        texts.compare();
        assert!(show(&texts).iter().all(|row| row.starts_with('*')));
    }

    fn side(texts: &Texts, side: Side) -> String {
        texts.lines(side).join("\n")
    }

    fn same(line: &Line) -> Line {
        line.clone()
    }

    /// Whether the hunks are what a new comparison finds.
    fn check(texts: &Texts) {
        let lines = Pair::of(|side| texts.lines(side).to_vec());
        let new = Texts::new(lines, texts.options());
        assert_eq!(texts.hunks(), new.hunks());
        assert_eq!(show(texts), show(&new));
    }

    #[test]
    fn differences_are_copied_and_taken_back() {
        let (left, right) = ("a\nb\nc\nd\ne\nf", "a\nB1\nB2\nc\ne\nF");
        let mut texts = texts(left, right, Options::default());
        assert_eq!(texts.hunks().len(), 3);
        texts.copy(1, Side::Right, same);
        assert_eq!(side(&texts, Side::Right), "a\nB1\nB2\nc\nd\ne\nF");
        check(&texts);
        texts.copy(0, Side::Left, same);
        assert_eq!(side(&texts, Side::Left), "a\nB1\nB2\nc\nd\ne\nf");
        check(&texts);
        assert!(texts.is_changed(Side::Left) && texts.is_changed(Side::Right));
        assert_eq!(texts.undo(), Some(0));
        assert_eq!(side(&texts, Side::Left), left);
        assert!(!texts.is_changed(Side::Left) && texts.is_changed(Side::Right));
        check(&texts);
        texts.redo();
        assert_eq!(side(&texts, Side::Left), "a\nB1\nB2\nc\nd\ne\nf");
        check(&texts);
        texts.undo();
        assert_eq!(texts.undo(), Some(1));
        assert_eq!(texts.undo(), None);
        assert_eq!(side(&texts, Side::Right), right);
        check(&texts);

        texts.copy_all(Side::Right, same);
        assert_eq!(side(&texts, Side::Right), left);
        assert!(texts.hunks().is_empty() && !texts.can_redo());
        texts.undo();
        assert_eq!(side(&texts, Side::Right), right);
        check(&texts);
        texts.redo();
        assert_eq!(side(&texts, Side::Right), left);
    }

    #[test]
    fn copying_works_when_other_things_are_ignored_later() {
        let mut texts = texts("A\nx\nb", "a\nx\nc", Options::default());
        texts.copy(1, Side::Right, same);
        let options = Options {
            ignore_case: true,
            ..Options::default()
        };
        texts.start_again(options);
        texts.compare();
        assert!(texts.hunks().is_empty());
        assert_eq!(texts.undo(), None);
        assert_eq!(side(&texts, Side::Right), "a\nx\nc");
        check(&texts);
        texts.redo();
        assert_eq!(side(&texts, Side::Right), "a\nx\nb");
        check(&texts);
    }

    #[test]
    fn it_is_known_what_was_saved() {
        let mut texts = texts("a\nx\nb", "1\nx\n2", Options::default());
        texts.copy(0, Side::Left, same);
        let state = texts.state(Side::Left);
        texts.copy(0, Side::Left, same);
        // The disk is slow, and the user is not.
        texts.set_saved(Side::Left, state);
        assert!(texts.is_changed(Side::Left));
        texts.undo();
        assert!(!texts.is_changed(Side::Left));
        texts.undo();
        assert!(texts.is_changed(Side::Left));
        // Another change at the same place is another state.
        texts.copy(1, Side::Left, same);
        assert!(texts.is_changed(Side::Left) && !texts.is_changed(Side::Right));
    }

    #[test]
    fn copied_lines_can_be_adapted() {
        let mut texts = texts("a\r\nb", "x\nb", Options::default());
        let without_end = |line: &Line| Line::from(line.trim_end_matches('\r'));
        texts.copy(0, Side::Right, without_end);
        assert_eq!(side(&texts, Side::Right), "a\nb");
    }

    #[test]
    fn differences_can_come_one_after_the_other() {
        let left: Vec<_> = (0..500)
            .map(|line| (line * line % 37).to_string())
            .collect();
        let mut right = left.clone();
        right.splice(130..150, ["new".to_owned()]);
        right.splice(300..300, (0..70).map(|line| line.to_string()));
        let sides = Pair::of(|side| match side {
            Side::Left => to_lines(&left.join("\n")),
            Side::Right => to_lines(&right.join("\n")),
        });
        let options = Options::default();
        for size in [30, 100, 1000] {
            let mut texts = Texts::uncompared(sides.clone(), options);
            assert!(!texts.is_complete() && texts.row_count() == 0);
            let mut before = Vec::new();
            compare_with(size, &sides, options, &mut |part| {
                texts.add(part);
                let rows = show(&texts);
                // Only the last difference can still grow.
                let done = before
                    .iter()
                    .rposition(|row: &String| !row.starts_with('*'));
                let done = done.map_or(0, |row| row + 1);
                assert_eq!(rows[..done], before[..done]);
                before = rows;
                Wanted::More
            });
            assert!(texts.is_complete() && !texts.is_rough() && texts.progress() == 1.0);
            let is_apart = |two: &[Hunk]| two[0].lines.left.end < two[1].lines.left.start;
            assert!(texts.hunks().windows(2).all(is_apart));
            texts.copy_all(Side::Right, same);
            assert_eq!(texts.lines(Side::Left), texts.lines(Side::Right));
            assert_eq!(texts.row_count(), 500);
        }
    }

    #[test]
    fn what_nobody_has_compared_is_different() {
        let sides = Pair::new(to_lines("a\nb\nc"), to_lines("a\nb"));
        let mut texts = Texts::uncompared(sides, Options::default());
        texts.add(Part {
            hunks: Vec::new(),
            until: Pair::new(1, 1),
            is_rough: false,
        });
        assert_eq!(texts.progress(), 0.4);
        texts.give_up();
        assert_eq!(show(&texts), ["a|a", "*b|b", "*c|-"]);
        assert!(texts.is_complete() && texts.is_rough());
        texts.give_up();
        assert_eq!(texts.hunks().len(), 1);
    }

    #[test]
    fn large_texts_are_compared_by_someone_else_after_a_change() {
        let left = "x\n".repeat(PART);
        let mut texts = texts(&left, &format!("{left}Y"), Options::default());
        assert_eq!(texts.hunks().len(), 1);
        texts.copy(0, Side::Left, same);
        assert!(texts.is_complete() && texts.hunks().is_empty());
        let options = Options {
            ignore_case: true,
            ..Options::default()
        };
        texts.start_again(options);
        texts.compare();
        assert_eq!(texts.undo(), None);
        assert!(!texts.is_complete());
        texts.compare();
        assert_eq!(texts.hunks().len(), 1);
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
        let mut mixed = texts(&mixed(7), &mixed(13), Options::default());
        mixed.copy_all(Side::Left, same);
        assert_eq!(mixed.lines(Side::Left), mixed.lines(Side::Right));
        // Generous, because this also runs without optimisation on busy computers.
        assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
    }
}
