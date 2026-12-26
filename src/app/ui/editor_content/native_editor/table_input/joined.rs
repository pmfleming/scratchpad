//! Many small replacements as fewer larger ones.
//!
//! A column command on a table of thousands of rows replaces a bit of every
//! row. Made one by one, that cuts the document's text into two pieces per
//! row, which every later read and edit of it pays for, and so many edits
//! have their lines classified again in the background, while the table shows
//! as text. So neighbouring rows are replaced together.
use std::ops::Range;

type Replacement = (Range<usize>, String);

/// Most replacements made: what a document applies as it does typed text.
const MAX_REPLACEMENTS: usize = 250;
/// Replacements over several lines that a document classifies at once: each
/// is a deletion and an insertion in its edit log.
const CLASSIFIED: usize = 30;
/// Most chars of such a replacement, well within the text it classifies.
const CLASSIFIED_CHARS: usize = 48 * 1024;

/// Replacements at the start that stay as they are. In a column command they
/// are those of the header and the delimiter row: with these gone for the
/// moment between a deletion and its insertion, the rows below would be no
/// table's, and all of them would be classified again.
const ALONE: usize = 2;

/// `replacements` (ascending, disjoint, in chars) as a few with the same
/// outcome if there are more than [`MAX_REPLACEMENTS`]; `text` reads the
/// chars of a range that one of them spans.
pub(super) fn joined(
    replacements: Vec<Replacement>,
    text: impl Fn(Range<usize>) -> String,
) -> Vec<Replacement> {
    if replacements.len() <= MAX_REPLACEMENTS {
        return replacements;
    }
    let ends = (replacements.first(), replacements.last());
    let span = match ends {
        (Some(first), Some(last)) => last.0.end - first.0.start,
        _ => 0,
    };
    // Two neighbouring groups together are longer than one may be.
    let classified = 2 * span / CLASSIFIED + 1;
    let longest = if classified <= CLASSIFIED_CHARS {
        classified
    } else {
        2 * span / MAX_REPLACEMENTS + 1
    };
    let mut groups = Vec::with_capacity(MAX_REPLACEMENTS);
    let mut group: Vec<Replacement> = Vec::new();
    for (index, replacement) in replacements.into_iter().enumerate() {
        let start = group.first().map(|(range, _)| range.start);
        let full = |start| index <= ALONE || replacement.0.end - start > longest;
        if start.is_some_and(full) {
            groups.push(join(std::mem::take(&mut group), &text));
        }
        group.push(replacement);
    }
    groups.push(join(group, &text));
    groups
}

/// The replacements of one group, not empty, as one.
fn join(mut group: Vec<Replacement>, text: &impl Fn(Range<usize>) -> String) -> Replacement {
    if group.len() == 1 {
        return group.remove(0);
    }
    let start = group.first().map_or(0, |(range, _)| range.start);
    let end = group.last().map_or(start, |(range, _)| range.end);
    let old = text(start..end);
    let mut chars = old.chars();
    let mut at = start;
    let mut new = String::with_capacity(old.len());
    for (range, inserted) in group {
        new.extend(chars.by_ref().take(range.start - at));
        new.push_str(&inserted);
        chars.by_ref().take(range.len()).for_each(drop);
        at = range.end;
    }
    (start..end, new)
}

#[cfg(test)]
mod tests {
    use super::{ALONE, CLASSIFIED, MAX_REPLACEMENTS, joined};
    use crate::app::app_state::test_support::Lcg;

    fn apply(text: &[char], replacements: &[(std::ops::Range<usize>, String)]) -> String {
        let mut text = text.to_vec();
        for (range, new) in replacements.iter().rev() {
            text.splice(range.clone(), new.chars());
        }
        text.into_iter().collect()
    }

    #[test]
    fn fewer_replacements_have_the_same_outcome() {
        let text: Vec<char> = "aé|東b\n".chars().cycle().take(20_000).collect();
        let mut random = Lcg(3);
        for count in [1, 250, 251, 900, 4_000] {
            let mut at = 0;
            let mut replacements = Vec::new();
            for index in 0..count {
                let start = at + random.below(4);
                let end = (start + random.below(2)).min(text.len());
                replacements.push((start.min(end)..end, format!("<{index}>")));
                at = end;
            }
            let expected = apply(&text, &replacements);
            let fewer = joined(replacements.clone(), |range| text[range].iter().collect());
            let most = if count > MAX_REPLACEMENTS {
                CLASSIFIED + ALONE + 1
            } else {
                count
            };
            assert!(fewer.len() <= most, "{}", fewer.len());
            assert!(
                fewer
                    .windows(2)
                    .all(|pair| pair[0].0.end <= pair[1].0.start)
            );
            assert_eq!(apply(&text, &fewer), expected, "{count}");
            if count <= MAX_REPLACEMENTS {
                assert_eq!(fewer, replacements);
            }
        }
    }
}
