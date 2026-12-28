pub(super) mod accents;
mod ascii;
mod word_boundary;

use super::SearchProgram;
use ascii::{find_ascii_case_insensitive_matches, find_ascii_case_sensitive_matches};
use memchr::memmem;
use std::ops::Range;
use word_boundary::{WholeWordMatcher, ascii_whole_word_allows, whole_word_allows};

const INTERRUPT_CHECK_INTERVAL: u16 = 1024;
/// The one character outside ASCII whose lower case is an ASCII letter, "k".
const KELVIN_SIGN: &str = "\u{212A}";

pub(super) fn plain_text_matches<F>(
    text: &str,
    program: &SearchProgram,
    limit: usize,
    should_continue: &mut F,
) -> Option<Vec<Range<usize>>>
where
    F: FnMut() -> bool,
{
    let whole_word = program.options.whole_word;
    if let Some(query) = &program.accentless
        && !(text.is_ascii() && program.query.is_ascii())
    {
        let find = accents::find_matches_ignoring_accents;
        return find(text, query, whole_word, limit, should_continue);
    }
    if let Some(finder) = &program.finder {
        return find_matches_case_sensitive_impl(text, finder, whole_word, limit, should_continue);
    }
    find_matches_case_insensitive_impl(text, &program.query, whole_word, limit, should_continue)
}

/// Kept out of line: the search with match-case, which runs once for each of
/// many short names too, would pay for the size of this one.
#[inline(never)]
fn find_matches_case_insensitive_impl(
    text: &str,
    query: &str,
    whole_word: bool,
    limit: usize,
    should_continue: &mut impl FnMut() -> bool,
) -> Option<Vec<Range<usize>>> {
    if !only_ascii_matches(text, query) {
        return find_matches_unicode_case_insensitive_impl(
            text,
            query,
            whole_word,
            limit,
            should_continue,
        );
    }
    let bytes = text.as_bytes();
    if text.is_ascii() {
        // ASCII byte offsets are char offsets.
        let accept = |start, end| {
            ascii_whole_word_allows(bytes, whole_word, start, end).then_some(start..end)
        };
        return find_ascii_case_insensitive_matches(
            bytes,
            query.as_bytes(),
            accept,
            limit,
            should_continue,
        );
    }
    let whole_word_matcher = WholeWordMatcher::new(text, whole_word);
    let mut char_cursor = ByteToCharCursor::default();
    let accept = |start_byte, end_byte| {
        whole_word_matcher
            .allows_byte_range(start_byte, end_byte)
            .then(|| {
                // Matches can overlap, so the cursor stays at the start of this one.
                let start = char_cursor.advance_to(text, start_byte);
                start..start + query.len()
            })
    };
    find_ascii_case_insensitive_matches(bytes, query.as_bytes(), accept, limit, should_continue)
}

/// Whether without match-case nothing in `text` but ASCII can match `query`.
/// It goes by the query as typed: a Kelvin sign in it finds a "k".
fn only_ascii_matches(text: &str, query: &str) -> bool {
    query.is_ascii()
        && (!query.contains(['k', 'K'])
            || memmem::find(text.as_bytes(), KELVIN_SIGN.as_bytes()).is_none())
}

pub(super) fn collect_regex_matches<F>(
    text: &str,
    regex: &regex::Regex,
    whole_word: bool,
    limit: usize,
    should_continue: &mut F,
) -> Option<Vec<Range<usize>>>
where
    F: FnMut() -> bool,
{
    let whole_word_matcher = WholeWordMatcher::new(text, whole_word);
    if text.is_ascii() {
        // ASCII byte offsets are char offsets.
        let bytes = text.as_bytes();
        return collect_matches(
            regex.find_iter(text),
            |matched| {
                let (start, end) = (matched.start(), matched.end());
                whole_word_allows(true, bytes, &whole_word_matcher, whole_word, start, end)
                    .then_some(start..end)
            },
            limit,
            should_continue,
        );
    }
    let mut char_cursor = ByteToCharCursor::default();
    collect_matches(
        regex.find_iter(text),
        |matched| {
            let (start, end) = char_cursor.byte_range(text, matched.start(), matched.end());
            whole_word_matcher
                .allows_byte_range(matched.start(), matched.end())
                .then_some(start..end)
        },
        limit,
        should_continue,
    )
}

// All matcher paths share cancellation cadence and the limit+1 overflow sentinel.
// Always inlined: a call for each of many short names is a third of their cost.
#[inline(always)]
fn collect_matches<T>(
    candidates: impl IntoIterator<Item = T>,
    mut match_range: impl FnMut(T) -> Option<Range<usize>>,
    limit: usize,
    should_continue: &mut impl FnMut() -> bool,
) -> Option<Vec<Range<usize>>> {
    let mut interrupt = InterruptCheck::default();
    let mut matches = Vec::new();
    for candidate in candidates {
        if interrupt.should_abort(should_continue) {
            return None;
        }
        if let Some(range) = match_range(candidate) {
            matches.push(range);
            if matches.len() > limit {
                return Some(matches);
            }
        }
    }
    should_continue().then_some(matches)
}

#[derive(Default)]
struct ByteToCharCursor {
    byte_pos: usize,
    char_pos: usize,
}

impl ByteToCharCursor {
    fn byte_range(&mut self, text: &str, start_byte: usize, end_byte: usize) -> (usize, usize) {
        let start = self.advance_to(text, start_byte);
        let end = self.advance_to(text, end_byte);
        (start, end)
    }

    fn advance_to(&mut self, text: &str, byte_index: usize) -> usize {
        debug_assert!(self.byte_pos <= byte_index);
        self.char_pos += text[self.byte_pos..byte_index].chars().count();
        self.byte_pos = byte_index;
        self.char_pos
    }
}

#[derive(Default)]
struct InterruptCheck {
    steps_until_check: u16,
}

impl InterruptCheck {
    #[inline(always)]
    fn should_abort<F>(&mut self, should_continue: &mut F) -> bool
    where
        F: FnMut() -> bool,
    {
        if self.steps_until_check == 0 {
            self.steps_until_check = INTERRUPT_CHECK_INTERVAL - 1;
            return !should_continue();
        }

        self.steps_until_check -= 1;
        false
    }
}

fn find_matches_case_sensitive_impl(
    text: &str,
    finder: &memmem::Finder<'_>,
    whole_word: bool,
    limit: usize,
    should_continue: &mut impl FnMut() -> bool,
) -> Option<Vec<Range<usize>>> {
    let query_len = finder.needle().len();
    if query_len > text.len() {
        return Some(Vec::new());
    }

    if text.is_ascii() {
        return find_ascii_case_sensitive_matches(
            text.as_bytes(),
            finder,
            whole_word,
            limit,
            should_continue,
        );
    }

    let whole_word_matcher = WholeWordMatcher::new(text, whole_word);
    let mut char_cursor = ByteToCharCursor::default();
    collect_matches(
        finder.find_iter(text.as_bytes()),
        |start_byte| {
            let end_byte = start_byte + query_len;
            if !text.is_char_boundary(start_byte)
                || !text.is_char_boundary(end_byte)
                || !whole_word_matcher.allows_byte_range(start_byte, end_byte)
            {
                return None;
            }
            let (start, end) = char_cursor.byte_range(text, start_byte, end_byte);
            Some(start..end)
        },
        limit,
        should_continue,
    )
}

/// The first character of the lower case of `letter`; most text is ASCII, for
/// which it need not be looked up.
fn first_in_lower_case(letter: char) -> Option<char> {
    if letter.is_ascii() {
        Some(letter.to_ascii_lowercase())
    } else {
        letter.to_lowercase().next()
    }
}

/// A match has as many characters as the query, and the lower case of each of
/// them, one after the other, gives the lower case of the query. So "i" and a
/// combining dot do not match "İ", whose lower case they are.
fn find_matches_unicode_case_insensitive_impl(
    text: &str,
    query: &str,
    whole_word: bool,
    limit: usize,
    should_continue: &mut impl FnMut() -> bool,
) -> Option<Vec<Range<usize>>> {
    let query_chars = query.chars().count();
    let query_lower: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    let whole_word_matcher = WholeWordMatcher::new(text, whole_word);
    let starts = text.char_indices();
    let ends = text
        .char_indices()
        .map(|(offset, _)| offset)
        .chain(std::iter::once(text.len()))
        .skip(query_chars);
    collect_matches(
        starts.zip(ends).enumerate(),
        |(start, ((start_byte, first), end_byte))| {
            (first_in_lower_case(first) == query_lower.first().copied()
                && text[start_byte..end_byte]
                    .chars()
                    .flat_map(char::to_lowercase)
                    .eq(query_lower.iter().copied())
                && whole_word_matcher.allows_byte_range(start_byte, end_byte))
            .then_some(start..start + query_chars)
        },
        limit,
        should_continue,
    )
}

#[cfg(test)]
mod tests {
    use super::{
        Range, SearchProgram, WholeWordMatcher, collect_matches,
        find_matches_unicode_case_insensitive_impl, plain_text_matches,
    };
    use crate::app::services::search::SearchOptions;

    /// The matcher as it was before it was rewritten for speed, unchanged, with
    /// the two helpers it had. The present one is judged by it.
    fn old_matcher(
        text: &str,
        query: &str,
        whole_word: bool,
        limit: usize,
        should_continue: &mut impl FnMut() -> bool,
    ) -> Option<Vec<Range<usize>>> {
        let query_char_len = query.chars().count();
        let char_to_byte = char_to_byte_map(text);
        let char_count = char_to_byte.len().saturating_sub(1);
        if query_char_len > char_count {
            return Some(Vec::new());
        }

        let whole_word_matcher = WholeWordMatcher::new(text, whole_word);
        collect_matches(
            0..=char_count - query_char_len,
            |start| {
                let end = start + query_char_len;
                let start_byte = char_to_byte[start];
                let end_byte = char_to_byte[end];
                (matches_unicode_case_insensitive(&text[start_byte..end_byte], query)
                    && whole_word_matcher.allows_byte_range(start_byte, end_byte))
                .then_some(start..end)
            },
            limit,
            should_continue,
        )
    }

    fn char_to_byte_map(text: &str) -> Vec<usize> {
        let mut offsets = text
            .char_indices()
            .map(|(offset, _)| offset)
            .collect::<Vec<_>>();
        offsets.push(text.len());
        offsets
    }

    fn matches_unicode_case_insensitive(candidate: &str, query: &str) -> bool {
        candidate
            .chars()
            .flat_map(char::to_lowercase)
            .eq(query.chars().flat_map(char::to_lowercase))
    }

    fn found(text: &str, query: &str, whole_word: bool, limit: usize) -> Vec<Range<usize>> {
        let options = SearchOptions {
            whole_word,
            ..SearchOptions::default()
        };
        let program = SearchProgram::compile(query, options).unwrap();
        plain_text_matches(text, &program, limit, &mut || true).unwrap()
    }

    /// Compares every way through the matcher with the old matcher; the matches.
    fn assert_as_before(text: &str, query: &str) -> Vec<Range<usize>> {
        for whole_word in [true, false] {
            let all = old_matcher(text, query, whole_word, usize::MAX, &mut || true).unwrap();
            for limit in [0, 1, 2, all.len(), usize::MAX] {
                let label = format!("{query:?} in {text:?}, words {whole_word}, limit {limit}");
                // One over the limit tells the caller that there are more.
                let kept = &all[..all.len().min(limit.saturating_add(1))];
                assert_eq!(found(text, query, whole_word, limit), kept, "{label}");
                let general = find_matches_unicode_case_insensitive_impl(
                    text,
                    query,
                    whole_word,
                    limit,
                    &mut || true,
                );
                assert_eq!(general.unwrap(), kept, "general: {label}");
            }
        }
        found(text, query, false, usize::MAX)
    }

    #[test]
    fn letters_match_without_regard_to_case_as_they_did_before() {
        // The characters at which matches start.
        let starts = |found: Vec<Range<usize>>| -> Vec<usize> {
            found.into_iter().map(|range| range.start).collect()
        };
        let cases: [(&str, &str, &[usize]); 16] = [
            // The Kelvin sign, in the text and as the query.
            ("5 \u{212A} k K é", "k", &[2, 4, 6]),
            ("k K kk", "\u{212A}", &[0, 2, 4, 5]),
            ("to\u{212A}en é token", "TOKEN", &[0, 8]),
            // "İ" in lower case is an i and a combining dot, two characters.
            ("i\u{307} İ i I é", "İ", &[3]),
            ("i\u{307} İ i I", "i\u{307}", &[0]),
            ("İ i", "i", &[2]),
            ("Straße STRASSE STRAẞE", "straße", &[0, 15]),
            ("éSS ß", "ss", &[1]),
            // The sigma at the end of a word is another letter.
            ("ΟΔΟΣ οδος οδοσ", "οδοσ", &[0, 10]),
            ("σ ς Σ", "Σ", &[0, 4]),
            ("éaaa", "aa", &[1, 2]),
            ("ééé", "ÉÉ", &[0, 1]),
            ("東京 Token 東京都", "東京", &[0, 9]),
            ("a😀B😀b", "😀b", &[1, 3]),
            ("é", "ab", &[]),
            ("é", "", &[]),
        ];
        for (text, query, expected) in cases {
            let found = if query.is_empty() {
                found(text, query, false, usize::MAX)
            } else {
                assert_as_before(text, query)
            };
            assert_eq!(starts(found), expected, "{query}");
        }
        // An accented letter beside a match is part of its word.
        for (text, query, expected) in [("fooé éfoo foo", "FOO", 10), ("東k k", "K", 3)] {
            let found = found(text, query, true, usize::MAX);
            assert_eq!(starts(found), [expected], "{query}");
        }
    }

    /// The short way reads bytes and holds that only one character outside
    /// ASCII has a lower case in it.
    #[test]
    fn only_the_kelvin_sign_is_an_ascii_letter_in_lower_case() {
        let ascii_in_lower_case: Vec<char> = ('\u{80}'..=char::MAX)
            .filter(|letter| letter.to_lowercase().all(|lower| lower.is_ascii()))
            .collect();
        assert_eq!(ascii_in_lower_case, ['\u{212A}']);
        assert_eq!(super::KELVIN_SIGN, "\u{212A}");
    }

    #[test]
    fn random_texts_match_as_they_did_before() {
        const LETTERS: &[char] = &[
            'a', 'A', 'b', 'k', 'K', '\u{212A}', 'i', 'I', 'İ', 'ı', '\u{307}', 's', 'S', 'ß', 'ẞ',
            'σ', 'ς', 'Σ', 'é', 'É', 'ω', 'Ω', '\u{2126}', '\u{1C5}', '\u{1C6}', '東', '😀', ' ',
            '_', '7',
        ];
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        let mut random = |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 33) as usize % below
        };
        let mut matched = 0;
        for _ in 0..20_000 {
            // A few letters only, so that queries are found.
            let letters: Vec<char> = (0..=random(4))
                .map(|_| LETTERS[random(LETTERS.len())])
                .collect();
            let (text_chars, query_chars) = (1 + random(24), 1 + random(3));
            let mut word = |length: usize| -> String {
                (0..length)
                    .map(|_| letters[random(letters.len())])
                    .collect()
            };
            let (text, query) = (word(text_chars), word(query_chars));
            matched += assert_as_before(&text, &query).len();
        }
        assert!(matched > 20_000, "{matched}");
    }

    #[test]
    fn a_replaced_query_stops_every_way_through_the_matcher() {
        let text = "ka é ".repeat(4_096);
        for query in ["k", "ka", "é", "a é"] {
            let mut calls = 0;
            let program = SearchProgram::compile(query, SearchOptions::default()).unwrap();
            let stopped = plain_text_matches(&text, &program, usize::MAX, &mut || {
                calls += 1;
                calls < 3
            });
            assert_eq!((stopped, calls), (None, 3), "{query}");
        }
    }
}
