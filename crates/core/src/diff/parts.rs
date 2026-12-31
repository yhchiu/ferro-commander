//! Finds the lines that are different, part by part.
//!
//! For texts with millions of lines, the time that a comparison needs grows much faster than
//! the texts. So these are compared in parts, which end at a line that both sides have. What
//! moved further than that shows up as removed and added.

use super::text::{Hunk, Line, Options};
use crate::sync::{Pair, Side};
use imara_diff::{Algorithm, Diff, IndentHeuristic, IndentLevel, InternedInput, Token};
use std::{borrow::Cow, ops::Range};

/// Lines on each side that are compared at once.
pub(super) const PART: usize = 200_000;
/// Parts of texts with only few different lines are smaller by this, because these take longer.
const FEW: usize = 10;
/// Lines that are read between two looks at what is wanted.
const STEP: usize = 1 << 16;

/// What whoever gets the results wants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    More,
    /// The rest at once, even if that finds more differences than necessary.
    Rough,
    Nothing,
}

/// Differences that were found one after the other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub hunks: Vec<Hunk>,
    /// So many lines of both texts are compared now.
    pub until: Pair<usize>,
    /// Lines were only compared with the one next to them.
    pub is_rough: bool,
}

/// Compares two texts, and tells about each part of the result. The last one comes with the
/// end of both texts, unless nothing is wanted anymore.
pub fn compare(lines: &Pair<Vec<Line>>, options: Options, found: &mut dyn FnMut(Part) -> Wanted) {
    compare_with(PART, lines, options, found);
}

pub(super) fn compare_with(
    part: usize,
    lines: &Pair<Vec<Line>>,
    options: Options,
    found: &mut dyn FnMut(Part) -> Wanted,
) {
    let mut comparison = Comparison {
        part,
        input: InternedInput::default(),
        at: Pair::default(),
        end: Pair::of(|side| lines[side].len()),
        found,
        is_over: false,
        local: Vec::new(),
    };
    comparison.read(lines, options);
    comparison.run();
}

struct Comparison<'a, 'f> {
    part: usize,
    /// Both texts, with a number for every line. The same lines have the same number.
    input: InternedInput<Cow<'a, str>>,
    /// Everything before this is compared.
    at: Pair<usize>,
    end: Pair<usize>,
    found: &'f mut dyn FnMut(Part) -> Wanted,
    is_over: bool,
    /// Smaller numbers for the lines of a part. Zero for all others.
    local: Vec<u32>,
}

/// Lines with numbers from 0 on.
struct Numbered {
    lines: Pair<Vec<Token>>,
    /// Which line a number means.
    names: Vec<Token>,
}

impl Numbered {
    /// Whether most lines are there so often that they do not show what belongs together. Then
    /// the time grows with the square of the size.
    fn repeat(&self) -> bool {
        const OFTEN: u32 = 64;
        let mut counts = vec![0u32; self.names.len()];
        for line in &self.lines.left {
            counts[line.0 as usize] += 1;
        }
        let right = &self.lines.right;
        let is_often = |line: &&Token| counts[line.0 as usize] >= OFTEN;
        right.iter().filter(is_often).count() * 2 > right.len()
    }
}

impl<'a> Comparison<'a, '_> {
    fn read(&mut self, lines: &'a Pair<Vec<Line>>, options: Options) {
        for side in Side::BOTH {
            let Self {
                found,
                is_over,
                input,
                ..
            } = self;
            let lines = lines[side].iter().enumerate().map_while(|(index, line)| {
                if !*is_over && index.is_multiple_of(STEP) {
                    *is_over = found(nothing()) == Wanted::Nothing;
                }
                (!*is_over).then(|| options.reduce(line))
            });
            match side {
                Side::Left => input.update_before(lines),
                Side::Right => input.update_after(lines),
            }
        }
    }

    fn lines(&self, side: Side) -> &[Token] {
        match side {
            Side::Left => &self.input.before,
            Side::Right => &self.input.after,
        }
    }

    fn run(&mut self) {
        if self.is_over {
            return;
        }
        if Side::BOTH.iter().all(|&side| self.end[side] <= self.part) {
            return self.go_to(&self.end.clone());
        }
        // What is the same at the beginning and at the end takes no time. Some of it can matter
        // for where a difference begins and ends.
        let (left, right) = (self.lines(Side::Left), self.lines(Side::Right));
        let both = left.iter().zip(right);
        let start = both.take_while(|(left, right)| left == right).count();
        let both = left[start..].iter().rev().zip(right[start..].iter().rev());
        let rest = both.take_while(|(left, right)| left == right).count();
        let start = start.saturating_sub(self.part / 100);
        let rest = rest.saturating_sub(self.part / 100);
        let limit = Pair::of(|side| self.end[side] - rest);
        self.report(Vec::new(), Pair::new(start, start), false);
        for cut in self.cuts(&limit) {
            self.go_to(&cut);
        }
        self.report(Vec::new(), self.end, false);
    }

    /// Where parts begin and end. Between two of them there are at most as many lines as in a
    /// part, unless there is no good place.
    fn cuts(&self, limit: &Pair<usize>) -> Vec<Pair<usize>> {
        let mut cuts = Vec::new();
        let mut last = self.at;
        let mut before: Option<Pair<usize>> = None;
        let is_far = |from: &Pair<usize>, to: &Pair<usize>| {
            Side::BOTH
                .iter()
                .any(|&side| to[side] - from[side] > self.part)
        };
        for place in self.common(limit) {
            if is_far(&last, &place)
                && let Some(cut) = before.take()
            {
                cuts.push(cut);
                last = cut;
            }
            before = Some(place);
        }
        if let Some(cut) = before.filter(|_| is_far(&last, limit)) {
            cuts.push(cut);
        }
        cuts.push(*limit);
        cuts
    }

    /// Lines that are only once in either text, in an order that is the same in both. As many
    /// as possible, so that a few which moved do not matter.
    fn common(&self, limit: &Pair<usize>) -> Vec<Pair<usize>> {
        const NEVER: u32 = u32::MAX;
        const OFTEN: u32 = u32::MAX - 1;
        let places = |side: Side| {
            let mut places = vec![NEVER; self.input.interner.num_tokens() as usize];
            let lines = &self.lines(side)[self.at[side]..limit[side]];
            for (place, line) in (self.at[side] as u32..).zip(lines) {
                let known = &mut places[line.0 as usize];
                *known = if *known == NEVER { place } else { OFTEN };
            }
            places
        };
        let (left, right) = (places(Side::Left), places(Side::Right));
        let lines = self.lines(Side::Left)[self.at.left..limit.left].iter();
        let mut pairs = Vec::new();
        for (place, line) in (self.at.left as u32..).zip(lines) {
            let (left, right) = (left[line.0 as usize], right[line.0 as usize]);
            if left == place && right < OFTEN {
                pairs.push((left, right));
            }
        }
        drop((left, right));
        // For each length of a row, the pair that ends it soonest, and for each pair the one
        // before it.
        let mut ends: Vec<u32> = Vec::new();
        let mut previous = vec![NEVER; pairs.len()];
        for (index, (_, right)) in pairs.iter().enumerate() {
            let length = ends.partition_point(|&end| pairs[end as usize].1 < *right);
            if let Some(before) = length.checked_sub(1) {
                previous[index] = ends[before];
            }
            match ends.get_mut(length) {
                Some(end) => *end = index as u32,
                None => ends.push(index as u32),
            }
        }
        let mut row = Vec::with_capacity(ends.len());
        let mut next = ends.last().copied().unwrap_or(NEVER);
        while let Some(&(left, right)) = pairs.get(next as usize) {
            row.push(Pair::new(left as usize, right as usize));
            next = previous[next as usize];
        }
        row.reverse();
        row
    }

    /// Compares everything up to there.
    fn go_to(&mut self, limit: &Pair<usize>) {
        while !self.is_over && self.at != *limit {
            let left = Pair::of(|side| limit[side] - self.at[side]);
            if left.left == 0 || left.right == 0 {
                let lines = Pair::of(|side| self.at[side]..limit[side]);
                self.report(vec![Hunk { lines }], *limit, false);
                continue;
            }
            let window = |part: usize| {
                // The last part may be a little larger than the others.
                let is_last = Side::BOTH.iter().all(|&side| left[side] <= part + part / 2);
                match is_last {
                    true => left,
                    false => Pair::of(|side| left[side].min(part)),
                }
            };
            let mut size = window(self.part);
            let mut lines = self.numbered(&size);
            let few = self.part / FEW;
            let mut algorithm = Algorithm::Histogram;
            if Side::BOTH.iter().any(|&side| size[side] > few) && lines.repeat() {
                // The other one looks for rare lines.
                algorithm = Algorithm::Myers;
                size = window(few);
                lines = self.numbered(&size);
            }
            let mut hunks = self.compare(&lines, algorithm);
            let mut end = Pair::of(|side| self.at[side] + size[side]);
            if end != *limit
                && let Some(next) = self.good_end(&hunks, &size)
            {
                end = Pair::of(|side| hunks[next].lines[side].start);
                hunks.truncate(next);
            }
            self.report(hunks, end, false);
        }
    }

    /// The hunk before which a part should end. Near its end, lines are often taken for the
    /// same only because the right ones come later. Many of them in a row are no accident.
    fn good_end(&self, hunks: &[Hunk], size: &Pair<usize>) -> Option<usize> {
        let end = Pair::of(|side| self.at[side] + size[side]);
        let mut last = self.at.left;
        // At least half of the part is finished.
        let is_late = |hunk: &Hunk| {
            Side::BOTH.iter().any(|&side| {
                let before = hunk.lines[side].start - self.at[side];
                before > 0 && before * 2 >= size[side]
            })
        };
        let runs = hunks.iter().enumerate().filter_map(|(index, hunk)| {
            let length = hunk.lines.left.start - last;
            last = hunk.lines.left.end;
            is_late(hunk).then_some((index, length))
        });
        let best = runs.max_by_key(|&(_, length)| length)?;
        let rest = end.left - hunks.last()?.lines.left.end;
        (best.1 >= rest).then_some(best.0)
    }

    /// The next lines, with small numbers. The library needs memory for each number.
    fn numbered(&mut self, size: &Pair<usize>) -> Numbered {
        let mut names = Vec::new();
        self.local
            .resize(self.input.interner.num_tokens() as usize, 0);
        let mut local = std::mem::take(&mut self.local);
        let lines = Pair::of(|side| {
            let lines = &self.lines(side)[self.at[side]..][..size[side]];
            let lines = lines.iter().map(|&line| {
                let number = &mut local[line.0 as usize];
                if *number == 0 {
                    names.push(line);
                    *number = names.len() as u32;
                }
                Token(*number - 1)
            });
            lines.collect()
        });
        for name in &names {
            local[name.0 as usize] = 0;
        }
        self.local = local;
        Numbered { lines, names }
    }

    fn compare(&self, numbered: &Numbered, algorithm: Algorithm) -> Vec<Hunk> {
        let Numbered { lines, names } = numbered;
        let mut diff = Diff::default();
        let count = names.len() as u32;
        diff.compute_with(algorithm, &lines.left, &lines.right, count);
        // Puts the limits of a hunk where people expect them, such as at empty lines.
        let indent = |token: Token| {
            let line = &self.input.interner[names[token.0 as usize]];
            IndentLevel::for_ascii_line(line.bytes(), 4)
        };
        diff.postprocess_with(&lines.left, &lines.right, IndentHeuristic::new(indent));
        let range = |lines: Range<u32>, side: Side| {
            self.at[side] + lines.start as usize..self.at[side] + lines.end as usize
        };
        let hunks = diff.hunks().map(|hunk| Hunk {
            lines: Pair {
                left: range(hunk.before, Side::Left),
                right: range(hunk.after, Side::Right),
            },
        });
        hunks.collect()
    }

    /// Tells what was found, and does what is wanted then.
    fn report(&mut self, hunks: Vec<Hunk>, until: Pair<usize>, is_rough: bool) {
        if self.is_over {
            return;
        }
        self.at = until;
        let part = Part {
            hunks,
            until,
            is_rough,
        };
        self.is_over = self.at == self.end;
        match (self.found)(part) {
            Wanted::Nothing => self.is_over = true,
            Wanted::Rough if !self.is_over => {
                let hunks = self.line_by_line();
                self.report(hunks, self.end, true);
                self.is_over = true;
            }
            _ => {}
        }
    }

    /// Compares each line only with the one next to it.
    fn line_by_line(&self) -> Vec<Hunk> {
        let lines = Pair::of(|side| &self.lines(side)[self.at[side]..]);
        let mut hunks = Vec::new();
        let mut add = |start: usize, end: Pair<usize>| {
            hunks.push(Hunk {
                lines: Pair::of(|side| {
                    self.at[side] + start.min(end[side])..self.at[side] + end[side]
                }),
            });
        };
        let both = lines.left.len().min(lines.right.len());
        let mut start = None;
        for index in 0..both {
            match (lines.left[index] == lines.right[index], start) {
                (true, Some(first)) => {
                    add(first, Pair::new(index, index));
                    start = None;
                }
                (false, None) => start = Some(index),
                _ => {}
            }
        }
        if start.is_some() || lines.left.len() != lines.right.len() {
            let end = Pair::new(lines.left.len(), lines.right.len());
            add(start.unwrap_or(both), end);
        }
        hunks
    }
}

fn nothing() -> Part {
    Part {
        hunks: Vec::new(),
        until: Pair::default(),
        is_rough: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::to_lines;

    fn compare_in(part: usize, lines: &Pair<Vec<Line>>) -> Vec<Part> {
        let mut parts = Vec::new();
        compare_with(part, lines, Options::default(), &mut |part| {
            parts.push(part);
            Wanted::More
        });
        parts
    }

    /// Everything that is not in a hunk has to be the same. Returns how many lines that is.
    fn check(lines: &Pair<Vec<Line>>, parts: &[Part]) -> usize {
        let mut at = Pair::<usize>::default();
        let mut count = 0;
        let hunks = parts.iter().flat_map(|part| &part.hunks);
        let end = Hunk {
            lines: Pair::of(|side| lines[side].len()..lines[side].len()),
        };
        for hunk in hunks.chain([&end]) {
            let same = Pair::of(|side| &lines[side][at[side]..hunk.lines[side].start]);
            assert_eq!(same.left, same.right);
            count += same.left.len();
            at = Pair::of(|side| hunk.lines[side].end);
        }
        let last = parts.last().unwrap();
        assert_eq!(last.until, Pair::of(|side| lines[side].len()));
        let places = parts.windows(2).map(|two| (&two[0].until, &two[1].until));
        for (before, after) in places {
            // Before that, both texts are read.
            assert!(before.left <= after.left && before.right <= after.right);
        }
        count
    }

    struct Dice(u64);

    impl Dice {
        fn next(&mut self, most: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (self.0 >> 33) as usize % most
        }
    }

    fn text(lines: impl IntoIterator<Item = usize>) -> Vec<Line> {
        lines
            .into_iter()
            .map(|line| line.to_string().into())
            .collect()
    }

    /// The same text with some lines added, removed and changed.
    fn edited(lines: &[Line], dice: &mut Dice, rate: usize) -> Vec<Line> {
        let mut edited = Vec::new();
        for line in lines {
            match dice.next(rate) {
                0 => {}
                1 => edited.extend(text([dice.next(1 << 30)])),
                2 => edited.extend([line.clone(), line.clone()]),
                _ => edited.push(line.clone()),
            }
        }
        edited
    }

    #[test]
    fn parts_fit_together() {
        let mut dice = Dice(5);
        // Lines that are there once, some of which repeat, and only few different ones.
        for kinds in [1 << 30, 3000, 40, 3] {
            let left = text((0..40_000).map(|_| dice.next(kinds)));
            let right = edited(&left, &mut dice, 50);
            let lines = Pair::new(left, right);
            let whole = check(&lines, &compare_in(1 << 20, &lines));
            for part in [2000, 10_000, 30_000] {
                let parts = compare_in(part, &lines);
                let same = check(&lines, &parts);
                assert!(parts.len() > 40_000 / part, "{kinds}, {part}");
                assert!(
                    same * 100 >= whole * 95,
                    "{kinds}, {part}: {same} of {whole}"
                );
            }
        }
    }

    #[test]
    fn small_changes_in_a_large_text_are_found_exactly() {
        let mut dice = Dice(8);
        let left = text((0..20_000).map(|_| dice.next(1 << 30)));
        let mut right = left.clone();
        right.remove(18_000);
        // Much more than a part.
        right.splice(9000..9000, text(0..7000));
        right[100] = "new".into();
        let lines = Pair::new(left, right);
        let parts = compare_in(1000, &lines);
        assert_eq!(check(&lines, &parts), 19_998);
        let hunks: usize = parts.iter().map(|part| part.hunks.len()).sum();
        assert!(hunks <= 3 + 7, "{hunks}");
    }

    #[test]
    fn texts_with_little_in_common() {
        let mut dice = Dice(2);
        let mixed = text((0..30_000).map(|_| dice.next(100)));
        let other = text(100_000..130_000);
        let same = text(std::iter::repeat_n(7, 30_000));
        let one = text([7]);
        let empty = to_lines("");
        let all = [&mixed, &other, &same, &one, &empty];
        for left in all {
            for right in all {
                let lines = Pair::new(left.clone(), right.clone());
                let parts = compare_in(1000, &lines);
                let same = check(&lines, &parts);
                let size = left.len().max(right.len());
                assert!(parts.len() < 10 + 8 * size / 1000, "{}", parts.len());
                if left == right {
                    assert_eq!(same, left.len());
                    assert!(parts.iter().all(|part| part.hunks.is_empty()));
                }
            }
        }
        let lines = Pair::new(mixed.clone(), mixed.iter().rev().cloned().collect());
        assert!(check(&lines, &compare_in(1000, &lines)) > 1000);
    }

    #[test]
    fn whoever_waits_can_stop_or_hurry() {
        let mut dice = Dice(4);
        let left = text((0..10_000).map(|_| dice.next(50)));
        let right = edited(&left, &mut dice, 20);
        let lines = Pair::new(left, right);
        for stop in 0..6 {
            let mut parts = Vec::new();
            compare_with(1000, &lines, Options::default(), &mut |part| {
                parts.push(part);
                match parts.len() > stop {
                    true => Wanted::Nothing,
                    false => Wanted::More,
                }
            });
            assert_eq!(parts.len(), stop + 1);
        }
        let mut parts = Vec::new();
        compare_with(1000, &lines, Options::default(), &mut |part| {
            let is_late = part.until.left > 5000;
            parts.push(part);
            if is_late { Wanted::Rough } else { Wanted::More }
        });
        check(&lines, &parts);
        let rough: Vec<_> = parts.iter().map(|part| part.is_rough).collect();
        assert!(rough.iter().rposition(|rough| !rough) == Some(rough.len() - 2));
        assert!(rough.len() < 12);
    }
}
