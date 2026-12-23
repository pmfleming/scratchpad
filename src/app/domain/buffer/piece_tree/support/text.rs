use super::super::{PREVIEW_MAX_CHARS, PieceTreeMetrics};
use memchr::memchr_iter;

pub(in crate::app::domain::buffer::piece_tree) struct PieceTextMetrics {
    pub(crate) byte_len: usize,
    pub(crate) char_len: usize,
    pub(crate) newline_count: usize,
    pub(crate) is_ascii: bool,
}

pub(in crate::app::domain::buffer::piece_tree) fn measure_text(text: &str) -> PieceTextMetrics {
    let bytes = text.as_bytes();
    let byte_len = bytes.len();
    if bytes.is_ascii() {
        return PieceTextMetrics {
            byte_len,
            char_len: byte_len,
            newline_count: memchr_iter(b'\n', bytes).count(),
            is_ascii: true,
        };
    }

    PieceTextMetrics {
        byte_len,
        char_len: text.chars().count(),
        newline_count: memchr_iter(b'\n', bytes).count(),
        is_ascii: false,
    }
}

pub(in crate::app::domain::buffer::piece_tree) fn recalculate_prefix_metrics<T>(
    items: &[T],
    start_chars: &mut Vec<usize>,
    start_newlines: &mut Vec<usize>,
    metrics_of: impl Fn(&T) -> PieceTreeMetrics,
) -> PieceTreeMetrics {
    let mut metrics = PieceTreeMetrics::default();
    start_chars.clear();
    start_newlines.clear();

    let mut current_chars = 0usize;
    let mut current_newlines = 0usize;
    for item in items {
        start_chars.push(current_chars);
        start_newlines.push(current_newlines);

        let item_metrics = metrics_of(item);
        metrics.add_assign(item_metrics);
        current_chars += item_metrics.chars;
        current_newlines += item_metrics.newlines;
    }

    metrics
}

pub(in crate::app::domain::buffer::piece_tree) fn byte_range_for_char_range(
    text: &str,
    start_char: usize,
    end_char: usize,
) -> std::ops::Range<usize> {
    let start = byte_index_for_char_offset(text, start_char);
    let end = byte_index_for_char_offset(text, end_char);
    start..end
}

pub(in crate::app::domain::buffer::piece_tree) fn byte_index_for_char_offset(
    text: &str,
    char_offset: usize,
) -> usize {
    if char_offset == 0 {
        return 0;
    }
    if text.is_ascii() {
        return char_offset.min(text.len());
    }

    let bytes = text.as_bytes();
    let mut block_start = 0;
    let mut chars_before = 0;
    for block in bytes.as_chunks::<CHAR_COUNT_BLOCK>().0 {
        let starts = usize::from(
            block
                .iter()
                .map(|byte| u8::from(starts_char(*byte)))
                .sum::<u8>(),
        );
        if chars_before + starts > char_offset {
            break;
        }
        chars_before += starts;
        block_start += CHAR_COUNT_BLOCK;
    }
    let mut starts = (block_start..bytes.len()).filter(|index| starts_char(bytes[*index]));
    starts.nth(char_offset - chars_before).unwrap_or(text.len())
}

/// Bytes whose characters are counted together; at most 255, so that the count
/// fits the byte the compiler can add up many of at once.
const CHAR_COUNT_BLOCK: usize = 128;

/// Whether a character of valid UTF-8 starts at `byte`.
#[inline]
fn starts_char(byte: u8) -> bool {
    byte & 0b1100_0000 != 0b1000_0000
}

pub(in crate::app::domain::buffer::piece_tree) fn compact_preview(line_text: &str) -> String {
    let trimmed = line_text.trim();
    let Some((end_byte, _)) = trimmed.char_indices().nth(PREVIEW_MAX_CHARS) else {
        return trimmed.to_owned();
    };
    format!("{}...", &trimmed[..end_byte])
}

#[cfg(test)]
mod char_offset_tests {
    use super::byte_index_for_char_offset;

    #[test]
    fn every_character_is_found_at_its_byte_in_texts_around_the_block_size() {
        for unit in ["a", "é", "東", "🦀", "ab é東\n🦀"] {
            for count in [1, 31, 32, 33, 43, 64, 127, 128, 129, 300] {
                let text = unit.repeat(count);
                let starts: Vec<_> = text.char_indices().map(|(index, _)| index).collect();
                for (offset, start) in starts.iter().enumerate() {
                    assert_eq!(byte_index_for_char_offset(&text, offset), *start);
                }
                for past in [starts.len(), starts.len() + 200] {
                    assert_eq!(byte_index_for_char_offset(&text, past), text.len());
                }
            }
        }
    }
}
