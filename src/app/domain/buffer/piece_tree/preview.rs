use super::slice::{previews_for_matches_in_contiguous_text, previews_for_matches_in_piece_spans};
use super::support::compact_preview;
use super::{PREVIEW_MAX_CHARS, PieceTreeLite};
use std::io;
use std::ops::Range;

/// The 1-based line and column of a match and the start of its line. The text
/// it reads is pinned first: an error, not a panic, when it cannot be read.
pub(crate) fn preview_for_match(
    tree: &PieceTreeLite,
    range_chars: &Range<usize>,
) -> io::Result<(usize, usize, String)> {
    let start = tree.normalize_char_range(range_chars.clone()).start;
    let line_index = tree.try_line_index_at_offset(start)?;
    let info = tree.try_line_info(line_index)?;
    let column = start.saturating_sub(info.start_char);
    // One character more than is shown tells whether the line goes on.
    let read = info.start_char..info.start_char + info.char_len.min(PREVIEW_MAX_CHARS + 1);
    let _pin = tree.pin_range(read.clone())?;
    let (line_text, truncated) = tree.extract_range_bounded(read, PREVIEW_MAX_CHARS);
    let mut preview = compact_preview(&line_text);
    if truncated && !preview.ends_with("...") {
        preview.push_str("...");
    }
    Ok((line_index + 1, column + 1, preview))
}

/// The preview of a match in text that is in memory.
pub(super) fn preview_of_loaded_match(
    tree: &PieceTreeLite,
    range_chars: &Range<usize>,
) -> (usize, usize, String) {
    preview_for_match(tree, range_chars).expect("previewed text must be in memory")
}

/// The previews of many matches in text that is in memory.
pub(crate) fn previews_for_matches(
    tree: &PieceTreeLite,
    ranges: &[Range<usize>],
    limit: usize,
) -> Vec<(usize, usize, String)> {
    let limited_ranges = &ranges[..ranges.len().min(limit)];
    if limited_ranges.is_empty() {
        return Vec::new();
    }

    if let Some(text) = tree.borrow_range(0..tree.len_chars()) {
        return previews_for_matches_in_contiguous_text(&text, limited_ranges);
    }

    previews_for_matches_in_piece_spans(tree, limited_ranges)
}
