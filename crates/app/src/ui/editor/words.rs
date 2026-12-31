//! Finds words and lines around the cursor.
//!
//! egui knows where words begin and end, but looks at the whole text for that. Here it only
//! gets the text that is near.

use egui::text::CCursor;
use egui::text_selection::text_cursor_state::{ccursor_next_word, ccursor_previous_word};
use std::ops::Range;

/// So many bytes are enough for most words.
const NEAR: usize = 1024;
/// A word that ends this close to the end of what egui gets may go on after it.
const EDGE: usize = 64;

/// The line around a place, without its end.
pub fn line(text: &str, at: usize) -> Range<usize> {
    let start = text[..at].rfind('\n').map_or(0, |end| end + 1);
    let end = text[at..].find('\n').map_or(text.len(), |end| at + end);
    start..end
}

/// Looks for a place in more and more text around `at`. It has to begin where words do.
fn search(text: &str, at: usize, find: impl Fn(&str, CCursor) -> CCursor) -> usize {
    let line = line(text, at);
    let mut near = NEAR;
    loop {
        let start = text.floor_char_boundary(at.saturating_sub(near));
        // Something else than a word surely begins with a line.
        let start = match text[start..line.start.max(start)].find('\n') {
            Some(end) if start > 0 => start + end + 1,
            _ => start,
        };
        let end = text.ceil_char_boundary((at + near).min(text.len()));
        let part = &text[start..end];
        let cursor = part[..at - start].chars().count();
        let found = find(part, CCursor::new(cursor)).index;
        let place = part.char_indices().nth(found);
        let place = place.map_or(part.len(), |(place, _)| place);
        let is_far = |edge: usize| place.abs_diff(edge) > EDGE;
        if (start == 0 || is_far(0)) && (end == text.len() || is_far(part.len())) {
            return start + place;
        }
        near *= 4;
    }
}

/// The end of the word after a place.
pub fn next(text: &str, at: usize) -> usize {
    search(text, at, ccursor_next_word)
}

/// The beginning of the word before a place.
pub fn previous(text: &str, at: usize) -> usize {
    search(text, at, ccursor_previous_word)
}

/// The word at a place. It never goes on in another line.
pub fn around(text: &str, at: usize) -> Range<usize> {
    let line = line(text, at);
    let (text, at) = (&text[line.clone()], at - line.start);
    line.start + previous(text, at)..line.start + next(text, at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn char_at(text: &str, byte: usize) -> usize {
        text[..byte].chars().count()
    }

    #[test]
    fn words_are_those_of_the_whole_text() {
        let long = "a-very/long.path_with_many/parts ".repeat(200);
        let texts = [
            "",
            "one",
            "one two  three.\n\n\n  four,five www.example.com\n",
            "\n\n",
            "中文 文字,ab 👍❤️ skvělá e\u{301}x\n\tnext\r\n",
            "x\n\n\n\n\n\n                    y",
            &long,
            &format!("{long}\n{}\nend", " ".repeat(5000)),
        ];
        for text in texts {
            let step = 1 + text.len() / 300;
            for at in (0..=text.len()).step_by(step) {
                let at = text.floor_char_boundary(at);
                let cursor = CCursor::new(char_at(text, at));
                let expected = ccursor_next_word(text, cursor).index;
                assert_eq!(char_at(text, next(text, at)), expected, "after {at}");
                let expected = ccursor_previous_word(text, cursor).index;
                assert_eq!(char_at(text, previous(text, at)), expected, "before {at}");
            }
        }
    }

    #[test]
    fn a_word_stays_in_its_line() {
        let text = "one two\n\nthree";
        let word = |at| &text[around(text, at)];
        assert_eq!(
            [word(1), word(5), word(8), word(11)],
            ["one", "two", "", "three"]
        );
        let whole = |at| &text[line(text, at)];
        assert_eq!(
            [whole(0), whole(7), whole(8), whole(14)],
            ["one two", "one two", "", "three"]
        );
    }

    #[test]
    fn long_texts_take_no_longer() {
        let text = "some words of a text\n".repeat(400_000);
        let start = std::time::Instant::now();
        for at in (0..text.len()).step_by(text.len() / 100) {
            assert!(next(&text, at) - at < 20 && at - previous(&text, at) < 20);
        }
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
    }
}
