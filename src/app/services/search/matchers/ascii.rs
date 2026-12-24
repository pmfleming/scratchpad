use super::collect_matches;
use super::word_boundary::ascii_whole_word_allows;
use memchr::{memchr2_iter, memmem};
use std::ops::Range;

#[inline]
pub(super) fn find_ascii_case_sensitive_matches(
    text: &[u8],
    finder: &memmem::Finder<'_>,
    whole_word: bool,
    limit: usize,
    should_continue: &mut impl FnMut() -> bool,
) -> Option<Vec<Range<usize>>> {
    let query_len = finder.needle().len();
    collect_matches(
        finder.find_iter(text),
        |start| {
            let end = start + query_len;
            ascii_whole_word_allows(text, whole_word, start, end).then_some(start..end)
        },
        limit,
        should_continue,
    )
}

/// Finds the ASCII `query` in any letter case. `text` can hold other
/// characters too: none of their bytes is ASCII. `accept` turns the start and
/// end of a match in bytes into its range, or refuses it. Matches can overlap.
pub(super) fn find_ascii_case_insensitive_matches(
    text: &[u8],
    query: &[u8],
    mut accept: impl FnMut(usize, usize) -> Option<Range<usize>>,
    limit: usize,
    should_continue: &mut impl FnMut() -> bool,
) -> Option<Vec<Range<usize>>> {
    if query.is_empty() || query.len() > text.len() {
        return Some(Vec::new());
    }
    let query = query.to_ascii_lowercase();
    let starts = memchr2_iter(query[0], query[0].to_ascii_uppercase(), text);
    if query.len() == 1 {
        let accept = |start| accept(start, start + 1);
        return collect_matches(starts, accept, limit, should_continue);
    }
    let last_query_byte = query[query.len() - 1];
    let middle_query = &query[1..query.len() - 1];
    collect_matches(
        starts,
        |start| {
            let end = start + query.len();
            let candidate = text.get(start..end)?;
            (candidate[query.len() - 1].to_ascii_lowercase() == last_query_byte
                && candidate[1..query.len() - 1]
                    .iter()
                    .zip(middle_query)
                    .all(|(text, query)| text.to_ascii_lowercase() == *query))
            .then(|| accept(start, end))?
        },
        limit,
        should_continue,
    )
}
