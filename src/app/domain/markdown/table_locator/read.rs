//! Reads of the lines of a table block that lie beyond the visible slice.
//!
//! Every read is bounded before any text is read: by the rows and bytes a
//! grid table may still take, worked out from line metadata (a window of
//! at most that many chars; a single line longer than a table may be is
//! rejected without being read). Reads below the slice, and of one line,
//! also stop once more bytes than a table may hold have arrived. Text is
//! pinned, read with fallible range reads (never line by line), and counted
//! in the Markdown counters. A failed read, or a block that does not end
//! within the bounds, answers `None`, which leaves the block plain source.
use super::grid::{GridRow, is_blank, is_short_boundary};
use crate::app::capacity_metrics;
use crate::app::domain::buffer::PieceTreeLite;
use std::ops::Range;

/// Chars read beyond a grid's byte budget, to find the blank line that ends
/// its block (a blank line may hold some spaces).
const BOUNDARY_SLACK_CHARS: usize = 64;

/// What a block may still take beyond the slice.
#[derive(Clone, Copy, Debug)]
pub(super) struct Budget {
    pub(super) rows: usize,
    pub(super) bytes: usize,
}

impl Budget {
    fn max_chars(self) -> usize {
        self.bytes.saturating_add(BOUNDARY_SLACK_CHARS)
    }

    /// The window's own bound in bytes: at most [`Self::max_chars`] chars of
    /// at most four bytes each.
    fn max_window_bytes(self) -> usize {
        self.max_chars().saturating_mul(4)
    }
}

/// The lines of the block that continues above line `top`, in document
/// order, up to (not including) the blank line or document start that ends
/// it. `None` if the block has more than `budget` allows, holds a line that
/// is not a strict row, ends at a blank line too long to bound a grid
/// ([`super::grid::MAX_BOUNDARY_CHARS`]), or a read fails.
pub(super) fn block_above(tree: &PieceTreeLite, top: usize, budget: Budget) -> Option<Vec<String>> {
    let from = top.saturating_sub(budget.rows + 1);
    let _pin = tree.pin_lines(from..top).ok()?;
    let start = tree.line_info(from).start_char;
    let end = tree.line_info(top).start_char;
    let clipped = end - start > budget.max_chars();
    let window = if clipped {
        end - budget.max_chars()..end
    } else {
        start..end
    };
    let text = read_range(tree, window, budget.max_window_bytes())?;
    // The window ends with the line break before `top`.
    let lines: Vec<&str> = text.strip_suffix('\n')?.split('\n').collect();
    let mut rows = Vec::new();
    for (index, line) in lines.iter().enumerate().rev() {
        if index == 0 && clipped {
            return None; // a partial line: the block does not end in budget
        }
        if is_blank(line) {
            rows.reverse();
            return is_short_boundary(line).then_some(rows);
        }
        push_row(&mut rows, line, budget)?;
    }
    rows.reverse();
    (from == 0 && !clipped).then_some(rows)
}

/// The lines of the block that continues from line `bottom` down, up to
/// (not including) the blank line or document end that ends it. `None` as
/// for [`block_above`].
pub(super) fn block_below(
    tree: &PieceTreeLite,
    bottom: usize,
    line_count: usize,
    budget: Budget,
) -> Option<Vec<String>> {
    let to = bottom.saturating_add(budget.rows + 1).min(line_count);
    if to <= bottom {
        return Some(Vec::new());
    }
    let _pin = tree.pin_lines(bottom..to).ok()?;
    let start = tree.line_info(bottom).start_char;
    let last = tree.line_info(to - 1);
    let end = last.start_char + last.char_len;
    let clipped = end - start > budget.max_chars();
    let window = if clipped {
        start..start + budget.max_chars()
    } else {
        start..end
    };
    let text = read_block_below(tree, window, budget.max_chars())?;
    let lines: Vec<&str> = text.split('\n').collect();
    let mut rows = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if index + 1 == lines.len() && clipped {
            return None;
        }
        if is_blank(line) {
            return is_short_boundary(line).then_some(rows);
        }
        push_row(&mut rows, line, budget)?;
    }
    (to == line_count && !clipped).then_some(rows)
}

/// Line `line`'s text without its `\n`, if it has at most `max_bytes`
/// bytes. A line of more chars than that is rejected from line metadata
/// alone, before its text is pinned or copied (a char takes at least one
/// byte); the read stops as soon as more than `max_bytes` bytes arrive.
pub(super) fn line_text(tree: &PieceTreeLite, line: usize, max_bytes: usize) -> Option<String> {
    let _pin = tree.pin_lines(line..line + 1).ok()?;
    let info = tree.line_info(line);
    if info.char_len > max_bytes {
        return None;
    }
    read_range(
        tree,
        info.start_char..info.start_char + info.char_len,
        max_bytes,
    )
}

/// Adds `line` to a block's rows if it can still belong to a grid table.
fn push_row(rows: &mut Vec<String>, line: &str, budget: Budget) -> Option<()> {
    if rows.len() >= budget.rows || GridRow::parse(line).is_none() {
        return None;
    }
    rows.push(line.to_owned());
    Some(())
}

/// The text of `range`, or `None` if a read fails or it has more than
/// `max_bytes` bytes (the read then stops there). Counts what it copied.
fn read_range(tree: &PieceTreeLite, range: Range<usize>, max_bytes: usize) -> Option<String> {
    let _pin = tree.pin_range(range.clone()).ok()?;
    let mut text = String::with_capacity(range.len().min(max_bytes));
    let mut complete = true;
    for span in tree.try_spans_for_range(range) {
        match span {
            Ok(span) if text.len() + span.text.len() <= max_bytes => text.push_str(&span.text),
            _ => {
                complete = false;
                break;
            }
        }
    }
    capacity_metrics::record_markdown_read_beyond_slice(text.len());
    complete.then_some(text)
}

/// The text of `window`, which starts at a block's first line below the
/// slice, read only as far as the block can matter: once more than
/// `max_block_bytes` bytes have arrived, the read stops there if a blank
/// line (the block's end) is among them, and fails if not, the block's
/// lines alone being over budget. Counts what it copied.
fn read_block_below(
    tree: &PieceTreeLite,
    window: Range<usize>,
    max_block_bytes: usize,
) -> Option<String> {
    let _pin = tree.pin_range(window.clone()).ok()?;
    let mut text = String::new();
    let mut complete = true;
    for span in tree.try_spans_for_range(window) {
        let Ok(span) = span else {
            complete = false;
            break;
        };
        text.push_str(&span.text);
        if text.len() > max_block_bytes {
            complete = holds_blank_line(&text);
            break;
        }
    }
    capacity_metrics::record_markdown_read_beyond_slice(text.len());
    complete.then_some(text)
}

/// A complete (line-break-terminated) blank line is in `text`.
fn holds_blank_line(text: &str) -> bool {
    let mut lines = text.split('\n');
    lines.next_back();
    lines.any(is_blank)
}
