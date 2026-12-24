//! What is different within a line.

use super::Options;
use crate::sync::Pair;
use imara_diff::{Algorithm, Diff, InternedInput};
use std::ops::Range;

/// Of longer lines, only what they have in common at both ends is found.
const LONGEST: usize = 20_000;

/// Finds the parts of two lines that are different, as positions in bytes. If they have
/// next to nothing in common, everything is different.
pub fn words(left: &str, right: &str, options: Options) -> Pair<Vec<Range<usize>>> {
    let everything = || Pair {
        left: whole(left),
        right: whole(right),
    };
    if left.len().max(right.len()) > LONGEST {
        return ends(left, right);
    }
    let parts = Pair {
        left: divide(left),
        right: divide(right),
    };
    let mut input = InternedInput::default();
    input.update_before(
        parts
            .left
            .iter()
            .map(|part| options.reduce(&left[part.clone()])),
    );
    input.update_after(
        parts
            .right
            .iter()
            .map(|part| options.reduce(&right[part.clone()])),
    );
    let mut diff = Diff::compute(Algorithm::MyersMinimal, &input);
    diff.postprocess_no_heuristic(&input);
    let mut different = Pair::<Vec<Range<usize>>>::default();
    for hunk in diff.hunks() {
        add(&mut different.left, &parts.left, hunk.before, left, options);
        add(
            &mut different.right,
            &parts.right,
            hunk.after,
            right,
            options,
        );
    }
    // Single characters that are the same by chance only confuse.
    let letters = |text: &str| text.chars().filter(|c| c.is_alphanumeric()).count();
    let common = |text: &str, different: &[Range<usize>]| {
        let changed: usize = different
            .iter()
            .map(|part| letters(&text[part.clone()]))
            .sum();
        letters(text) - changed
    };
    let (total, common) = (
        letters(left).max(letters(right)),
        common(left, &different.left).min(common(right, &different.right)),
    );
    if common * 5 < total {
        return everything();
    }
    different
}

/// Everything between what two lines have in common at their start and at their end.
fn ends(left: &str, right: &str) -> Pair<Vec<Range<usize>>> {
    let pairs = left.char_indices().zip(right.chars());
    let mut same = pairs.skip_while(|((_, a), b)| a == b);
    let shorter = left.len().min(right.len());
    let start = same.next().map_or(shorter, |((at, _), _)| at);
    let pairs = left[start..]
        .chars()
        .rev()
        .zip(right[start..].chars().rev());
    let same = pairs.take_while(|(a, b)| a == b);
    let end: usize = same.map(|(a, _)| a.len_utf8()).sum();
    Pair::of(|side| {
        let range = start..[left, right][side as usize].len() - end;
        if range.is_empty() {
            Vec::new()
        } else {
            vec![range]
        }
    })
}

fn whole(text: &str) -> Vec<Range<usize>> {
    Vec::from_iter((!text.is_empty()).then_some(0..text.len()))
}

/// Adds the parts of a hunk, together with what is next to it already.
fn add(
    result: &mut Vec<Range<usize>>,
    parts: &[Range<usize>],
    hunk: Range<u32>,
    text: &str,
    options: Options,
) {
    let parts = &parts[hunk.start as usize..hunk.end as usize];
    let (Some(first), Some(last)) = (parts.first(), parts.last()) else {
        return;
    };
    let range = first.start..last.end;
    if options.reduce(&text[range.clone()]).is_empty() {
        return;
    }
    result.push(range);
}

/// Words, spaces between them, and everything else one by one.
fn divide(text: &str) -> Vec<Range<usize>> {
    #[derive(PartialEq, Clone, Copy)]
    enum Class {
        Word,
        Space,
        Single,
    }
    let class = |c: char| match c {
        c if c.is_whitespace() => Class::Space,
        // Scripts without spaces between words begin here.
        c if c.is_alphanumeric() && c < '\u{2e80}' => Class::Word,
        _ => Class::Single,
    };
    let mut parts: Vec<Range<usize>> = Vec::new();
    let mut before = Class::Single;
    for (start, c) in text.char_indices() {
        let (now, end) = (class(c), start + c.len_utf8());
        match parts.last_mut() {
            Some(part) if now == before && now != Class::Single => part.end = end,
            _ => parts.push(start..end),
        }
        before = now;
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both lines with the different parts in brackets.
    fn mark(left: &str, right: &str, options: Options) -> [String; 2] {
        let found = words(left, right, options);
        let mark = |text: &str, parts: &[Range<usize>]| {
            let mut result = text.to_owned();
            for part in parts.iter().rev() {
                result.insert(part.end, ']');
                result.insert(part.start, '[');
            }
            result
        };
        [mark(left, &found.left), mark(right, &found.right)]
    }

    #[test]
    fn different_words_are_found() {
        let check = |left: &str, right: &str, expected: [&str; 2]| {
            assert_eq!(mark(left, right, Options::default()), expected);
        };
        check(
            "let one = 1;",
            "let two = 1;",
            ["let [one] = 1;", "let [two] = 1;"],
        );
        check("a word", "a long word", ["a word", "a [long ]word"]);
        check("same", "same", ["same", "same"]);
        check(
            "檔案管理工具",
            "檔案總管工具",
            ["檔案管[理]工具", "檔案[總]管工具"],
        );
        // Too little in common.
        check(
            "one two three",
            "something else here",
            ["[one two three]", "[something else here]"],
        );
        check("", "new", ["", "[new]"]);
        check("  x", "    x", ["[  ]x", "[    ]x"]);
    }

    #[test]
    fn what_is_ignored_is_not_marked() {
        let options = Options {
            ignore_case: true,
            ignore_space: true,
        };
        let marked = mark("If ( a ) then b", "if (a) then  c", options);
        assert_eq!(marked, ["If ( a ) then [b]", "if (a) then  [c]"]);
    }

    #[test]
    fn long_lines_are_compared_at_their_ends() {
        let long = "word ".repeat(100_000);
        let ends = |left: &str, right: &str| {
            let found = words(left, right, Options::default());
            [found.left, found.right].map(|parts| match &parts[..] {
                [] => 0..0,
                [part] => part.clone(),
                _ => panic!("{parts:?}"),
            })
        };
        let changed = format!("{}文wo字{}", &long[..200_000], &long[200_000..]);
        assert_eq!(ends(&long, &changed), [0..0, 200_000..200_008]);
        assert_eq!(ends(&changed, &long), [200_000..200_008, 0..0]);
        assert_eq!(ends(&long, &long[..400_000]), [400_000..500_000, 0..0]);
        assert_eq!(ends(&long, &format!("{long}字")), [0..0, 500_000..500_003]);
        assert_eq!(ends(&long, "x"), [0..500_000, 0..1]);
    }
}
