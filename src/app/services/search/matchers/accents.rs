//! Plain-text search that ignores accents: "cafe" finds "café", and an accent
//! that was typed must be there. Text and query are compared letter by letter,
//! a letter being a character without its accents and the accents apart from
//! it, so it makes no difference whether an accent is a character of its own.
use super::{collect_matches, word_boundary::is_word_char};
use icu_normalizer::properties::{
    CanonicalCombiningClassMapBorrowed, CanonicalDecompositionBorrowed, Decomposed,
};
use smallvec::SmallVec;
use std::ops::Range;

/// Accents beyond these are not taken for part of the letter, which keeps the
/// length of a match within bounds.
const MAX_ACCENTS: usize = 8;
/// Stands for the bar of letters such as "ø", which Unicode does not take apart.
const STROKE: char = '\u{335}';

const DECOMPOSITION: CanonicalDecompositionBorrowed<'static> =
    CanonicalDecompositionBorrowed::new();
const COMBINING: CanonicalCombiningClassMapBorrowed<'static> =
    CanonicalCombiningClassMapBorrowed::new();

#[derive(Clone, Debug, PartialEq)]
struct Letter {
    base: char,
    /// In the order of their codes.
    accents: SmallVec<[char; MAX_ACCENTS]>,
}

impl Letter {
    /// The letter `text` starts with, and how many bytes and characters it has.
    fn first_of(text: &str, match_case: bool) -> Option<(Self, usize, usize)> {
        let mut chars = text.chars();
        let first = chars.next()?;
        let mut letter = Self::of(first, match_case);
        let (mut bytes, mut count) = (first.len_utf8(), 1);
        for accent in chars.take_while(|next| is_accent(*next)) {
            if letter.accents.len() == MAX_ACCENTS {
                break;
            }
            letter.accents.push(accent);
            bytes += accent.len_utf8();
            count += 1;
        }
        letter.accents.sort_unstable();
        Some((letter, bytes, count))
    }

    fn of(character: char, match_case: bool) -> Self {
        let mut accents = SmallVec::new();
        let mut base = character;
        while let Some((rest, accent)) = without_an_accent(base) {
            base = rest;
            accents.extend(accent);
        }
        if !match_case {
            // Only "İ" has more than one, and its dot is an accent by now.
            base = base.to_lowercase().next().unwrap_or(base);
        }
        Self { base, accents }
    }

    /// A stroke makes another symbol, as of "=" and "≠", so only letters and
    /// digits are found without theirs.
    fn is_found_in(&self, text: &Self) -> bool {
        let is_bare = || self.accents.is_empty() && self.base.is_alphanumeric();
        self.base == text.base && (self.accents == text.accents || is_bare())
    }
}

/// `character` with one accent less, and that accent; or another character
/// for the same thing, such as the Kelvin sign for "K".
fn without_an_accent(character: char) -> Option<(char, Option<char>)> {
    if character < '\u{C0}' {
        return None;
    }
    let bare = match character {
        'ø' => 'o',
        'Ø' => 'O',
        'ł' => 'l',
        'Ł' => 'L',
        'đ' => 'd',
        'Đ' => 'D',
        'ħ' => 'h',
        'Ħ' => 'H',
        'ŧ' => 't',
        'Ŧ' => 'T',
        _ => {
            return match DECOMPOSITION.decompose(character) {
                Decomposed::Singleton(same) => Some((same, None)),
                Decomposed::Expansion(rest, accent) if is_accent(accent) => {
                    Some((rest, Some(accent)))
                }
                _ => None,
            };
        }
    };
    Some((bare, Some(STROKE)))
}

/// Marks above and below letters, with the vowel signs of Hebrew and Arabic;
/// not those that are letters to their readers, as in Thai and Japanese.
fn is_accent(character: char) -> bool {
    match character {
        ..'\u{300}' => false,
        '\u{300}'..='\u{36F}' => true,
        _ => matches!(COMBINING.get_u8(character), 10..=36 | 200..),
    }
}

/// A query taken apart into its letters.
#[derive(Clone, Debug)]
pub(in crate::app::services::search) struct AccentlessQuery {
    letters: Box<[Letter]>,
    match_case: bool,
}

impl AccentlessQuery {
    pub(in crate::app::services::search) fn new(mut query: &str, match_case: bool) -> Self {
        let mut letters = Vec::new();
        while let Some((letter, bytes, _)) = Letter::first_of(query, match_case) {
            letters.push(letter);
            query = &query[bytes..];
        }
        Self {
            letters: letters.into(),
            match_case,
        }
    }

    pub(in crate::app::services::search) fn max_match_chars(&self) -> usize {
        self.letters.len().saturating_mul(1 + MAX_ACCENTS)
    }

    /// How many bytes and characters of the start of `text` match.
    fn match_at(&self, text: &str) -> Option<(usize, usize)> {
        let (mut bytes, mut chars) = (0, 0);
        for wanted in &self.letters {
            let (letter, letter_bytes, letter_chars) =
                Letter::first_of(&text[bytes..], self.match_case)?;
            if !wanted.is_found_in(&letter) {
                return None;
            }
            bytes += letter_bytes;
            chars += letter_chars;
        }
        Some((bytes, chars))
    }
}

/// Matches overlap without match-case and do not with it, as they do when
/// accents count.
#[inline(never)]
pub(super) fn find_matches_ignoring_accents(
    text: &str,
    query: &AccentlessQuery,
    whole_word: bool,
    limit: usize,
    should_continue: &mut impl FnMut() -> bool,
) -> Option<Vec<Range<usize>>> {
    let Some(first) = query.letters.first() else {
        return Some(Vec::new());
    };
    let mut free_from = 0;
    collect_matches(
        text.char_indices().enumerate(),
        |(start, (start_byte, character))| {
            // Most text is ASCII, for which nothing need be taken apart.
            if character.is_ascii() && !may_start(character, first.base) || start < free_from {
                return None;
            }
            let (bytes, chars) = query.match_at(&text[start_byte..])?;
            if whole_word && !is_whole_word(text, start_byte, start_byte + bytes) {
                return None;
            }
            if query.match_case {
                free_from = start + chars;
            }
            Some(start..start + chars)
        },
        limit,
        should_continue,
    )
}

fn may_start(character: char, base: char) -> bool {
    character.eq_ignore_ascii_case(&base)
}

fn is_whole_word(text: &str, start_byte: usize, end_byte: usize) -> bool {
    let mut before = text[..start_byte].chars().rev();
    let letter_before = before.find(|character| !is_accent(*character));
    let after = text[end_byte..].chars().next();
    !letter_before.is_some_and(is_word_char) && !after.is_some_and(is_word_char)
}

#[cfg(test)]
mod tests;
