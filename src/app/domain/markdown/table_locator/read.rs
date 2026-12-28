//! Reads of the lines around the visible slice, for the table finder.
//!
//! Every read is bounded before any text is read, from line metadata: a
//! window of lines by its lines and chars, one line by its length. Text is
//! pinned, read with fallible range reads (a window with one, never line by
//! line), and counted in the Markdown counters. A failed read answers
//! `None`, which leaves the tables that need it plain source.
use super::lines::{AwaitedText, PROBE_BYTES};
use crate::app::capacity_metrics;
use crate::app::domain::buffer::{PieceTreeLite, TextPin};
use std::ops::Range;

/// A line read beyond the slice, without its `\n`.
pub(super) struct ReadLine {
    pub(super) text: String,
    /// All of the line; otherwise its start, more than [`PROBE_BYTES`]
    /// bytes, the line being longer than a window.
    pub(super) whole: bool,
}

impl ReadLine {
    fn whole(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            whole: true,
        }
    }
}

/// Pins the text that is read to find `lines`. With `awaited`, only if it is
/// in memory: `awaited` then says that some was missing, as for every read
/// here.
fn pin_lines(
    tree: &PieceTreeLite,
    lines: Range<usize>,
    awaited: Option<&mut AwaitedText>,
) -> Option<TextPin> {
    if awaited.is_some_and(|awaited| !awaited.has_lines(tree, lines.clone())) {
        return None;
    }
    tree.pin_lines(lines).ok()
}

/// The lines right above line `top`, the nearest first: at least one, at
/// most `max_lines`, as many as `max_chars` chars hold.
pub(super) fn lines_above(
    tree: &PieceTreeLite,
    top: usize,
    (max_lines, max_chars): (usize, usize),
    mut awaited: Option<&mut AwaitedText>,
) -> Option<Vec<ReadLine>> {
    let nearest = top.checked_sub(1)?;
    let from = top.saturating_sub(max_lines);
    let _pin = pin_lines(tree, from..top, awaited.as_deref_mut())?;
    let start = tree.line_info(from).start_char;
    let end = tree.line_info(top).start_char;
    let clipped = end - start > max_chars;
    let window = if clipped {
        end - max_chars..end
    } else {
        start..end
    };
    let text = read_range(tree, window, usize::MAX, awaited.as_deref_mut())?;
    // The window ends with the line break before `top`, and starts inside a
    // line if it is clipped.
    let mut lines: Vec<ReadLine> = text
        .strip_suffix('\n')?
        .rsplit('\n')
        .map(ReadLine::whole)
        .collect();
    if clipped {
        lines.pop();
    }
    if lines.is_empty() {
        lines.push(line_start(tree, nearest, awaited)?);
    }
    Some(lines)
}

/// The first of `lines`, in order: at least one, as many as `max_chars`
/// chars hold.
pub(super) fn lines_below(
    tree: &PieceTreeLite,
    lines: Range<usize>,
    max_chars: usize,
    mut awaited: Option<&mut AwaitedText>,
) -> Option<Vec<ReadLine>> {
    let last = lines
        .end
        .checked_sub(1)
        .filter(|last| *last >= lines.start)?;
    let _pin = pin_lines(tree, lines.clone(), awaited.as_deref_mut())?;
    let start = tree.line_info(lines.start).start_char;
    let last = tree.line_info(last);
    let end = last.start_char + last.char_len;
    let clipped = end - start > max_chars;
    let window = start..if clipped { start + max_chars } else { end };
    let text = read_range(tree, window, usize::MAX, awaited.as_deref_mut())?;
    let mut read: Vec<ReadLine> = text.split('\n').map(ReadLine::whole).collect();
    if clipped {
        read.pop();
    }
    if read.is_empty() {
        read.push(line_start(tree, lines.start, awaited)?);
    }
    Some(read)
}

/// The start of a line longer than a window.
fn line_start(
    tree: &PieceTreeLite,
    line: usize,
    awaited: Option<&mut AwaitedText>,
) -> Option<ReadLine> {
    let info = tree.line_info(line);
    let chars = info.start_char..info.start_char + info.char_len.min(PROBE_BYTES + 1);
    Some(ReadLine {
        text: read_range(tree, chars, usize::MAX, awaited)?,
        whole: false,
    })
}

/// Line `line`'s text without its `\n`, if it has at most `max_bytes`
/// bytes. A line of more chars than that is rejected from line metadata
/// alone, before its text is pinned or copied (a char takes at least one
/// byte); the read stops as soon as more than `max_bytes` bytes arrive.
pub(in crate::app::domain::markdown) fn line_text(
    tree: &PieceTreeLite,
    line: usize,
    max_bytes: usize,
    mut awaited: Option<&mut AwaitedText>,
) -> Option<String> {
    let _pin = pin_lines(tree, line..line + 1, awaited.as_deref_mut())?;
    let info = tree.line_info(line);
    if info.char_len > max_bytes {
        return None;
    }
    read_range(
        tree,
        info.start_char..info.start_char + info.char_len,
        max_bytes,
        awaited,
    )
}

/// The text of `range`, or `None` if a read fails or it has more than
/// `max_bytes` bytes (the read then stops there). Counts what it copied.
fn read_range(
    tree: &PieceTreeLite,
    range: Range<usize>,
    max_bytes: usize,
    awaited: Option<&mut AwaitedText>,
) -> Option<String> {
    if awaited.is_some_and(|awaited| !awaited.has_text(tree, range.clone())) {
        return None;
    }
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
