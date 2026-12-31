//! What was changed in a text, to undo it. Keeps the changes instead of the whole text.

use egui::text::CCursorRange;
use std::{collections::VecDeque, ops::Range};

/// Changes that follow each other faster than this belong together, but not for longer than
/// the other time. In seconds.
const PAUSE: f64 = 1.0;
const LONGEST: f64 = 30.0;

/// So many bytes of texts are kept. The last change always is.
const MOST: usize = 48 << 20;

/// Something was put in the place of something else.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub at: usize,
    pub old: String,
    pub new: String,
}

impl Change {
    /// What is not the same in two texts.
    pub fn between(old: &str, new: &str) -> Self {
        let pairs = old.char_indices().zip(new.chars());
        let mut same = pairs.skip_while(|((_, a), b)| a == b);
        let at = same
            .next()
            .map_or(old.len().min(new.len()), |((at, _), _)| at);
        let (old, new) = (&old[at..], &new[at..]);
        let pairs = old.chars().rev().zip(new.chars().rev());
        let same = pairs.take_while(|(a, b)| a == b);
        let end: usize = same.map(|(a, _)| a.len_utf8()).sum();
        Self {
            at,
            old: old[..old.len() - end].to_owned(),
            new: new[..new.len() - end].to_owned(),
        }
    }

    /// Where the new text is.
    fn place(&self) -> Range<usize> {
        self.at..self.at + self.new.len()
    }

    /// Whether another change touches what this one has made.
    fn touches(&self, place: &Range<usize>) -> bool {
        place.start <= self.at + self.new.len() && self.at <= place.end
    }

    /// Makes one change of two. `text` is what this one has led to, and `new` comes in the
    /// place of a part of it.
    fn add(&mut self, text: &str, place: &Range<usize>, new: &str) {
        let mine = self.place();
        if place.start < mine.start {
            self.old.insert_str(0, &text[place.start..mine.start]);
            self.new.insert_str(0, &text[place.start..mine.start]);
            self.at = place.start;
        }
        if place.end > mine.end {
            self.old.push_str(&text[mine.end..place.end]);
            self.new.push_str(&text[mine.end..place.end]);
        }
        let place = place.start - self.at..place.end - self.at;
        self.new.replace_range(place, new);
    }
}

/// What is undone at once.
struct Step {
    change: Change,
    /// What was selected.
    before: CCursorRange,
    after: CCursorRange,
    began: f64,
    ended: f64,
    /// Nothing else belongs to it.
    is_closed: bool,
}

impl Step {
    fn size(&self) -> usize {
        size_of::<Self>() + self.change.old.capacity() + self.change.new.capacity()
    }
}

#[derive(Default)]
pub struct History {
    done: VecDeque<Step>,
    undone: Vec<Step>,
    /// How many bytes everything in `done` has.
    size: usize,
}

impl History {
    /// `text` is the one before `new` comes in the place of a part of it, and `before` what
    /// is selected there. `is_going_on` means that it belongs to the last change for sure.
    pub fn change(
        &mut self,
        time: f64,
        text: &str,
        place: Range<usize>,
        new: &str,
        before: CCursorRange,
        is_going_on: bool,
    ) {
        self.undone.clear();
        if let Some(last) = self.done.back_mut().filter(|last| !last.is_closed) {
            let is_soon = time - last.ended < PAUSE && time - last.began < LONGEST;
            if is_going_on || is_soon && last.change.touches(&place) {
                self.size -= last.size();
                last.change.add(text, &place, new);
                last.ended = time;
                self.size += last.size();
                return;
            }
        }
        let change = Change {
            at: place.start,
            old: text[place].to_owned(),
            new: new.to_owned(),
        };
        self.push(change, time, before);
    }

    fn push(&mut self, change: Change, time: f64, before: CCursorRange) {
        let step = Step {
            change,
            before,
            after: before,
            began: time,
            ended: time,
            is_closed: false,
        };
        self.size += step.size();
        self.done.push_back(step);
        while self.size > MOST && self.done.len() > 1 {
            let first = self.done.pop_front();
            self.size -= first.map_or(0, |step| step.size());
        }
    }

    /// Adds a change that belongs to no other one.
    pub fn close_with(&mut self, change: Change, before: CCursorRange, after: CCursorRange) {
        self.undone.clear();
        self.push(change, 0.0, before);
        self.select(after);
        self.close();
    }

    /// Whatever comes next is a change of its own.
    pub fn close(&mut self) {
        if let Some(last) = self.done.back_mut() {
            last.is_closed = true;
        }
    }

    /// Tells what is selected after the last change.
    pub fn select(&mut self, after: CCursorRange) {
        if let Some(last) = self.done.back_mut() {
            last.after = after;
        }
    }

    /// Returns what to do with the text, and what is selected then.
    pub fn undo(&mut self) -> Option<(Change, CCursorRange)> {
        loop {
            let step = self.done.pop_back()?;
            self.size -= step.size();
            let Change { at, old, new } = step.change.clone();
            let (is_nothing, before) = (old == new, step.before);
            self.undone.push(step);
            // Such as something that was typed and removed at once.
            if !is_nothing {
                let (old, new) = (new, old);
                return Some((Change { at, old, new }, before));
            }
        }
    }

    pub fn redo(&mut self) -> Option<(Change, CCursorRange)> {
        loop {
            let mut step = self.undone.pop()?;
            step.is_closed = true;
            let (change, after) = (step.change.clone(), step.after);
            self.size += step.size();
            self.done.push_back(step);
            if change.old != change.new {
                return Some((change, after));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::text::CCursor;

    fn cursor(at: usize) -> CCursorRange {
        CCursorRange::one(CCursor::new(at))
    }

    /// A text with its history.
    #[derive(Default)]
    struct Text {
        text: String,
        history: History,
        time: f64,
    }

    impl Text {
        fn put(&mut self, place: Range<usize>, new: &str) {
            let before = cursor(place.end);
            let after = cursor(place.start + new.len());
            let (text, history) = (&mut self.text, &mut self.history);
            history.change(self.time, text, place.clone(), new, before, false);
            history.select(after);
            text.replace_range(place, new);
        }

        fn follow(&mut self, step: Option<(Change, CCursorRange)>) -> Option<CCursorRange> {
            let (change, selected) = step?;
            let place = change.at..change.at + change.old.len();
            assert_eq!(self.text[place.clone()], change.old);
            self.text.replace_range(place, &change.new);
            Some(selected)
        }

        fn undo(&mut self) -> Option<CCursorRange> {
            let step = self.history.undo();
            self.follow(step)
        }

        fn redo(&mut self) -> Option<CCursorRange> {
            let step = self.history.redo();
            self.follow(step)
        }
    }

    #[test]
    fn typing_is_undone_at_once() {
        let mut text = Text::default();
        for (at, letter) in ["a", "b", "ç"].into_iter().enumerate() {
            text.put(at..at, letter);
            text.time += 0.2;
        }
        text.time += 5.0;
        text.put(4..4, "d");
        // Something else, even though it is soon.
        text.put(0..1, "A");
        // Removed again, with a letter that was there before.
        text.put(0..1, "");
        text.put(0..1, "B");
        assert_eq!(text.text, "Bçd");
        assert_eq!(text.undo(), Some(cursor(1)));
        assert_eq!(text.text, "abçd");
        assert_eq!(text.undo(), Some(cursor(4)));
        assert_eq!(text.text, "abç");
        assert_eq!(text.undo(), Some(cursor(0)));
        assert_eq!((text.undo(), &*text.text), (None, ""));
        assert_eq!(text.redo(), Some(cursor(4)));
        assert_eq!(text.redo(), Some(cursor(5)));
        assert_eq!(text.text, "abçd");
        // There is no way back to what was undone before another change.
        text.put(0..4, "");
        assert_eq!(text.redo(), None);
        text.undo();
        assert_eq!(text.text, "abçd");
    }

    #[test]
    fn what_changes_nothing_is_not_a_step() {
        let mut text = Text::default();
        text.put(0..0, "a");
        text.history.close();
        text.put(1..1, "bc");
        text.put(1..3, "");
        assert_eq!(text.undo(), Some(cursor(0)));
        assert_eq!((text.undo(), &*text.text), (None, ""));
        text.redo();
        assert_eq!((text.redo(), &*text.text), (None, "a"));
    }

    #[test]
    fn differences_are_found_between_characters() {
        for (old, new, at, was, is) in [
            ("", "", 0, "", ""),
            ("abc", "abc", 3, "", ""),
            ("abc", "abbc", 2, "", "b"),
            ("aé", "aè", 1, "é", "è"),
            ("aaa", "a", 1, "aa", ""),
            ("", "x", 0, "", "x"),
        ] {
            let (old_text, new_text) = (was.to_owned(), is.to_owned());
            let change = Change {
                at,
                old: old_text,
                new: new_text,
            };
            assert_eq!(Change::between(old, new), change, "{old} {new}");
        }
    }

    #[test]
    fn a_thousand_changes_come_back() {
        let mut state = 7_u64;
        let mut random = |most: usize| {
            state = state.wrapping_mul(6_364_136_223_846_793_005);
            state = state.wrapping_add(1);
            (state >> 33) as usize % most
        };
        let mut text = Text {
            text: "The first text, 文字, 😀\n".repeat(20),
            ..Text::default()
        };
        let mut texts = vec![text.text.clone()];
        for _ in 0..1000 {
            let place = [random(text.text.len() + 1), random(8)];
            let from = text.text.floor_char_boundary(place[0]);
            let to = text.text.floor_char_boundary(from + place[1]).max(from);
            let new = ["", "x", "\n", "字\n字", "longer than others"][random(5)];
            text.time += random(3) as f64;
            text.put(from..to, new);
            texts.push(text.text.clone());
        }
        // Not every text is a step of its own.
        let last = texts.last().unwrap().clone();
        let mut from = texts.len();
        let mut count = 0;
        while text.undo().is_some() {
            let found = texts[..from].iter().rposition(|old| *old == text.text);
            from = found.expect("this text was never there");
            count += 1;
        }
        assert_eq!(text.text, texts[0]);
        assert!(count > 500, "{count}");
        while text.redo().is_some() {}
        assert_eq!(text.text, last);
    }

    #[test]
    fn the_oldest_changes_are_forgotten() {
        let mut text = Text::default();
        for letter in ["a", "b", "c", "d"] {
            text.time += 5.0;
            let end = text.text.len();
            text.put(0..end, &letter.repeat(MOST / 5));
        }
        assert!(text.history.size <= MOST);
        assert_eq!(text.history.done.len(), 2);
        while text.undo().is_some() {}
        assert!(text.text.starts_with('b'));
        assert_eq!(text.history.size, 0);
    }
}
