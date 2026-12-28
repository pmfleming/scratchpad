//! Enter: a line starts with the indentation of the one before it and, in a
//! Markdown list or quote, with its markers.

use super::super::types::{CharCursor, CursorRange};
use super::{apply_list_nesting, apply_replacement};
use crate::app::domain::buffer::PieceTreeLite;
use crate::app::domain::markdown::{
    Continuation, DocumentFences, FenceState, continuation, indentation, may_open_fence,
};
use crate::app::domain::{BufferState, PieceSource};
use crate::app::services::settings_store::IndentationStyle;
use std::borrow::Cow;
use std::ops::Range;

/// Chars at the start of a line that are looked at for its indentation and
/// markers.
const HEAD_CHARS: usize = 512;
/// Lines that are looked at for a code fence when the scan for them is behind.
const UNSCANNED_LINES: usize = 64;

/// The start of the line `caret` is on, up to `caret`.
pub(super) fn line_head(tree: &PieceTreeLite, caret: usize) -> std::io::Result<Range<usize>> {
    let start = tree.try_line_info(tree.try_line_index_at_offset(caret)?)?;
    let start = start.start_char;
    Ok(start..caret.min(start + HEAD_CHARS))
}

/// Replaces the selection with a line break and what the next line starts
/// with. An item without text goes one level out instead, and the list ends
/// after the last. `fences`: Markdown is on. `None`, with nothing changed,
/// when the text cannot be read.
pub(in crate::app::ui::editor_content::native_editor) fn apply_line_break(
    buffer: &mut BufferState,
    cursor: &CursorRange,
    mut fences: Option<&mut DocumentFences>,
    step: (IndentationStyle, u8),
) -> Option<CursorRange> {
    let (start, end) = cursor.sorted_indices();
    let lines = fences.as_deref_mut().map(|fences| {
        fences.catch_up(buffer.document_mut());
        let tree = buffer.document().piece_tree();
        let line = tree.try_line_index_at_offset(start).ok();
        line.map_or(LineKind::Code, |line| line_kind(fences, tree, line))
    });
    let tree = buffer.document().piece_tree();
    let head_range = line_head(tree, start).ok()?;
    let head = tree.try_extract_range(head_range.clone()).ok()?;
    let next = match lines {
        None | Some(LineKind::Code) => Continuation::Starts(indentation(&head).to_owned()),
        Some(kind) => {
            // A long line has text before the caret, whatever the head holds.
            let ends = cursor.is_empty() && head_range.end == start && nothing_follows(tree, end);
            continuation(&head, ends, kind == LineKind::Text)
        }
    };
    if matches!(next, Continuation::Leaves { from: 0 })
        && !indentation(&head).is_empty()
        && let Some(fences) = fences
        && let Some(next) = apply_list_nesting(buffer, cursor, fences, true, step)
    {
        return Some(next);
    }
    let (range, text) = match next {
        Continuation::Starts(lead) => {
            let ending = buffer.document().preferred_line_ending_str();
            (start..end, format!("{ending}{lead}"))
        }
        Continuation::Leaves { from } => (head_range.start + from..end, String::new()),
    };
    let caret = CharCursor::new(range.start + text.chars().count());
    let next = CursorRange::one(caret);
    let text = Cow::Owned(text);
    apply_replacement(buffer, cursor, range, text, next, PieceSource::Edit).then_some(next)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LineKind {
    /// In a fenced code block, or not known not to be.
    Code,
    /// In no list or quote.
    Text,
    /// Indented code or HTML, which is not drawn as Markdown.
    Plain,
    Other,
}

/// What `line` is, with the scan for code blocks up to date or a few lines
/// behind.
pub(super) fn line_kind(fences: &DocumentFences, tree: &PieceTreeLite, line: usize) -> LineKind {
    let index = fences.index();
    let known = line.min(index.frontier().saturating_sub(1));
    let state = index.states(known..known + 1).next();
    if matches!(state, Some(FenceState::Inside { .. })) {
        return LineKind::Code;
    }
    if index.frontier() > line {
        return match state {
            Some(FenceState::Outside) => LineKind::Text,
            Some(FenceState::Unknown) => LineKind::Plain,
            _ => LineKind::Other,
        };
    }
    let unscanned = index.frontier()..line + 1;
    if unscanned.len() > UNSCANNED_LINES || unscanned.into_iter().any(|line| opens(tree, line)) {
        LineKind::Code
    } else {
        LineKind::Other
    }
}

/// Whether a code block may start (or end) on `line`.
fn opens(tree: &PieceTreeLite, line: usize) -> bool {
    let start = tree.try_line_info(line).map(|info| {
        let range = info.start_char..info.start_char + info.char_len.min(HEAD_CHARS);
        tree.try_extract_range(range)
    });
    !matches!(start, Ok(Ok(start)) if !may_open_fence(&start))
}

/// Whether nothing but spaces is left of the line from `index` on.
fn nothing_follows(tree: &PieceTreeLite, index: usize) -> bool {
    let mut cursor = tree.char_cursor(index);
    let after = std::iter::from_fn(|| cursor.next_char())
        .take(HEAD_CHARS)
        .find(|ch| !matches!(ch, ' ' | '\t'));
    after.is_none_or(|ch| matches!(ch, '\n' | '\r'))
}
