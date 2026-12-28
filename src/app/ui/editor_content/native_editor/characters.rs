//! Characters as a reader counts them: a letter with its accents, a family
//! or flag emoji, or a Windows line ending is one, however many chars it is
//! stored as. The caret and the delete keys go by these.

use crate::app::domain::buffer::PieceTreeLite;
use unicode_segmentation::UnicodeSegmentation;

/// A character of more chars than this is stepped through in parts.
const MAX_CHARS: usize = 64;

/// The end of the character that starts at `index`.
pub(super) fn next(tree: &PieceTreeLite, index: usize) -> usize {
    let mut cursor = tree.char_cursor(index);
    index + first_len(std::iter::from_fn(|| cursor.next_char()))
}

/// The start of the character that ends at `index`.
pub(super) fn previous(tree: &PieceTreeLite, index: usize) -> usize {
    let mut cursor = tree.char_cursor(index);
    index - last_len(std::iter::from_fn(|| cursor.previous_char())).min(index)
}

/// [`next`] in the text of one line.
pub(super) fn next_in(line: &str, index: usize) -> usize {
    index + first_len(line.chars().skip(index))
}

/// [`previous`] in the text of one line.
pub(super) fn previous_in(line: &str, index: usize) -> usize {
    let before = line.char_indices().nth(index);
    let before = &line[..before.map_or(line.len(), |(byte, _)| byte)];
    index - last_len(before.chars().rev()).min(index)
}

/// What Backspace deletes back to. Of the scripts whose vowels and tones are
/// typed one after the other, it takes back the last one typed.
pub(super) fn before_backspace(tree: &PieceTreeLite, index: usize) -> usize {
    let last = tree.char_cursor(index).peek_previous();
    if last.is_some_and(is_typed_in_parts) {
        return index - 1;
    }
    previous(tree, index)
}

/// [`before_backspace`] in the text of one line.
pub(super) fn before_backspace_in(line: &str, index: usize) -> usize {
    let last = index.checked_sub(1).and_then(|last| line.chars().nth(last));
    if last.is_some_and(is_typed_in_parts) {
        return index - 1;
    }
    previous_in(line, index)
}

/// Hebrew, Arabic, the scripts of India and South East Asia and their like;
/// not the parts of Korean syllables, which lie between them.
fn is_typed_in_parts(ch: char) -> bool {
    matches!(ch, '\u{590}'..='\u{10ff}' | '\u{1200}'..='\u{1cff}')
}

/// `index`, or the start of the character it is inside of.
pub(super) fn start_at(tree: &PieceTreeLite, index: usize) -> usize {
    let end = boundary_at(tree, index);
    if end == index {
        index
    } else {
        previous(tree, end)
    }
}

/// `index`, or the end of the character it is inside of.
pub(super) fn boundary_at(tree: &PieceTreeLite, index: usize) -> usize {
    let mut after = tree.char_cursor(index);
    let Some(right) = after.peek_next() else {
        return index;
    };
    // The text of both is found once, unless `index` is where a piece ends.
    let mut before = after.clone();
    let Some(left) = before.peek_previous() else {
        return index;
    };
    if always_apart(left, right) {
        return index;
    }
    let mut text: Vec<char> = std::iter::from_fn(|| before.previous_char())
        .take(MAX_CHARS)
        .collect();
    text.reverse();
    let mut end = index - text.len();
    text.extend(std::iter::from_fn(|| after.next_char()).take(MAX_CHARS));
    for character in String::from_iter(text).graphemes(true) {
        end += character.chars().count();
        if end >= index {
            break;
        }
    }
    end
}

/// Whether two neighbouring chars are never parts of one character. True
/// for most text, which then needs no segmentation.
fn always_apart(left: char, right: char) -> bool {
    const FIRST_COMBINING: char = '\u{300}';
    left < FIRST_COMBINING && right < FIRST_COMBINING && (left, right) != ('\r', '\n')
}

/// Chars of the first character of `text`; 1 without any.
fn first_len(text: impl Iterator<Item = char>) -> usize {
    let mut text = text.take(MAX_CHARS).peekable();
    let Some(first) = text.next() else {
        return 1;
    };
    if text.peek().is_none_or(|&next| always_apart(first, next)) {
        return 1;
    }
    let text: String = std::iter::once(first).chain(text).collect();
    char_len(text.graphemes(true).next())
}

/// Chars of the last character of a text given from its end; 1 without any.
fn last_len(reversed: impl Iterator<Item = char>) -> usize {
    let mut reversed = reversed.take(MAX_CHARS).peekable();
    let Some(last) = reversed.next() else {
        return 1;
    };
    if reversed.peek().is_none_or(|&left| always_apart(left, last)) {
        return 1;
    }
    let mut text: Vec<char> = std::iter::once(last).chain(reversed).collect();
    text.reverse();
    char_len(String::from_iter(text).graphemes(true).next_back())
}

fn char_len(character: Option<&str>) -> usize {
    character.map_or(1, |character| character.chars().count())
}

#[cfg(test)]
mod tests {
    use super::{MAX_CHARS, boundary_at, next, next_in, previous, previous_in};
    use crate::app::domain::buffer::PieceTreeLite;

    #[test]
    fn backspace_takes_back_one_typed_vowel_but_a_whole_accented_letter() {
        for (text, left) in [
            ("\u{915}\u{93f}", 1),
            ("\u{e01}\u{e35}\u{e48}", 2),
            ("\u{5e9}\u{5b8}", 1),
            ("e\u{301}", 0),
            ("1\u{fe0f}\u{20e3}", 0),
            ("👨‍👩‍👧", 0),
            ("\u{1100}\u{1161}", 0),
        ] {
            let tree = PieceTreeLite::from_string(text.to_owned());
            let end = text.chars().count();
            assert_eq!(super::before_backspace(&tree, end), left, "{text}");
            assert_eq!(super::before_backspace_in(text, end), left, "{text}");
        }
    }

    #[test]
    fn every_way_to_step_goes_by_whole_characters() {
        for characters in [
            &["a", "b", " ", "é"][..],
            &["e\u{301}", "x", "o\u{308}\u{323}", "\n"],
            &["👩\u{200d}👩\u{200d}👧\u{200d}👦", "👍🏽", "❤\u{fe0f}", "a"],
            &["🇳🇱", "🇧🇪", "🇳🇱", "x"],
            &["a", "\r\n", "\r\n", "b", "\r", "c"],
            &["한", "각", "日", "本"],
        ] {
            let text = characters.concat();
            let tree = PieceTreeLite::from_string(text.clone());
            let mut start = 0;
            for character in characters {
                let end = start + character.chars().count();
                assert_eq!(next(&tree, start), end, "{character:?} in {text:?}");
                assert_eq!(previous(&tree, end), start, "{character:?} in {text:?}");
                assert_eq!(next_in(&text, start), end);
                assert_eq!(previous_in(&text, end), start);
                assert_eq!(boundary_at(&tree, start), start);
                for inside in start + 1..end {
                    assert_eq!(boundary_at(&tree, inside), end, "in {character:?}");
                }
                start = end;
            }
        }
    }

    #[test]
    fn a_character_without_end_is_stepped_through_in_parts() {
        let tree = PieceTreeLite::from_string(format!("a{}", "\u{301}".repeat(1000)));
        assert_eq!(next(&tree, 0), MAX_CHARS);
        assert_eq!(previous(&tree, 1001), 1001 - MAX_CHARS);
        assert!((500..=500 + MAX_CHARS).contains(&boundary_at(&tree, 500)));
    }
}
