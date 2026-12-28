//! Edits inside one cell: typed, committed and pasted text, Backspace and
//! Delete (by character or word), and Cut. Each is checked against the cell
//! invariant before it is applied, and refused if it would change the row's
//! cells (see `domain::markdown::cell_edit`).
use super::super::characters::{before_backspace_in, next_in};
use super::super::word_boundary::{word_left_in, word_right_in};
use super::super::{CursorRange, editing};
use super::{CellCaret, TableOutcome};
use crate::app::domain::buffer::BULK_TEXT_BYTES;
use crate::app::domain::markdown::{
    cell_text, keeps_cells, keeps_cells_by_ends, widen_over_escapes,
};
use crate::app::domain::{BufferState, CharCursor, EditorViewState, PieceSource};
use std::borrow::Cow;
use std::ops::Range;

/// Text for a cell: borrowed, or a string the caller owns (a typed or
/// pasted event's) and lends, which a rule that queues it for the worker
/// takes instead of copying. A rule that takes it never falls through to
/// plain handling, so plain handling always gets the text whole.
#[derive(Debug)]
pub(in super::super) enum CellText<'t> {
    Borrowed(&'t str),
    Owned(&'t mut String),
}

impl CellText<'_> {
    fn as_str(&self) -> &str {
        match self {
            Self::Borrowed(text) => text,
            Self::Owned(text) => text,
        }
    }

    /// The text as a `String`: an owned one is taken, not copied.
    fn into_owned(self) -> String {
        match self {
            Self::Borrowed(text) => text.to_owned(),
            Self::Owned(text) => std::mem::take(text),
        }
    }
}

pub(super) fn insert(
    caret: &CellCaret,
    text: CellText<'_>,
    source: PieceSource,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
) -> TableOutcome {
    view.ime_preedit = None;
    let range = widen_over_escapes(caret.grid_row().text(), caret.selection.clone());
    if text.as_str().len() >= BULK_TEXT_BYTES {
        return queue_bulk_insert(caret, range, text.into_owned(), source, buffer, view);
    }
    let written = cell_text(text.as_str());
    if written.len() >= BULK_TEXT_BYTES {
        // Escaping pipes grew it (to at most twice its size) past what is
        // written here. Converted once; the worker's conversion of converted
        // text changes nothing.
        return queue_bulk_insert(caret, range, written.into_owned(), source, buffer, view);
    }
    if !keeps_cells(caret.grid_row(), caret.column, range.clone(), &written) {
        return TableOutcome::Done { changed: false };
    }
    let start = caret.at(range.start);
    let next = CursorRange::one(CharCursor::new(start + written.chars().count()));
    replace(caret, range, &written, next, source, buffer, view)
        .map_or(TableOutcome::Unavailable, |_| TableOutcome::Done {
            changed: true,
        })
}

pub(super) fn delete(
    caret: &CellCaret,
    forward: bool,
    word: bool,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
) -> TableOutcome {
    let Some(range) = deletion_range(caret, forward, word) else {
        return TableOutcome::Done { changed: false }; // at the cell's edge
    };
    let range = widen_over_escapes(caret.grid_row().text(), range);
    if !keeps_cells(caret.grid_row(), caret.column, range.clone(), "") {
        return TableOutcome::Done { changed: false };
    }
    let next = CursorRange::one(CharCursor {
        index: caret.at(range.start),
        prefer_next_row: forward,
    });
    replace(caret, range, "", next, PieceSource::Edit, buffer, view)
        .map_or(TableOutcome::Unavailable, |_| TableOutcome::Done {
            changed: true,
        })
}

/// Cuts a selection inside one cell. A caret cuts nothing: plain handling.
pub(super) fn cut(
    caret: &CellCaret,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
) -> TableOutcome {
    if caret.selection.is_empty() {
        return TableOutcome::Plain;
    }
    let range = widen_over_escapes(caret.grid_row().text(), caret.selection.clone());
    if !keeps_cells(caret.grid_row(), caret.column, range.clone(), "") {
        return TableOutcome::Done { changed: false };
    }
    let next = CursorRange::one(CharCursor {
        index: caret.at(range.start),
        prefer_next_row: true,
    });
    replace(caret, range, "", next, PieceSource::Cut, buffer, view)
        .map_or(TableOutcome::Unavailable, TableOutcome::Cut)
}

/// The line-local chars Backspace (or Delete, `forward`) removes: the
/// selection, else one char or one word, never past the cell's edge.
/// `None` at the edge.
fn deletion_range(caret: &CellCaret, forward: bool, word: bool) -> Option<Range<usize>> {
    if !caret.selection.is_empty() {
        return Some(caret.selection.clone());
    }
    let cell = caret.cell();
    let at = caret.caret;
    let chars = || caret.grid_row().text().chars().collect::<Vec<char>>();
    if forward {
        (at < cell.end).then(|| {
            let end = if word {
                word_right_in(&chars(), at).min(cell.end)
            } else {
                next_in(caret.grid_row().text(), at).min(cell.end)
            };
            at..end
        })
    } else {
        (at > cell.start).then(|| {
            let start = if word {
                word_left_in(&chars(), at).max(cell.start)
            } else {
                before_backspace_in(caret.grid_row().text(), at).max(cell.start)
            };
            start..at
        })
    }
}

/// Replaces line-local chars `range` of the caret's row with `text` as one
/// undo step and moves the caret to `next`. Returns the removed text, or
/// `None` (nothing changed) if the row could not be pinned or the text
/// cannot be read.
fn replace(
    caret: &CellCaret,
    range: Range<usize>,
    text: &str,
    next: CursorRange,
    source: PieceSource,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
) -> Option<String> {
    let row_chars = caret.at(0)..caret.at(caret.grid_row().char_len());
    let tree = buffer.document().piece_tree();
    let _pin = tree.pin_range(row_chars).ok()?;
    let range = caret.at(range.start)..caret.at(range.end);
    let removed = tree.extract_range_with_capacity(range.clone(), range.len());
    let applied = editing::apply_replacement(
        buffer,
        &caret.cursor,
        range,
        Cow::Borrowed(text),
        next,
        source,
    );
    if !applied {
        return None;
    }
    view.set_cursor_range_anchored(buffer, next);
    Some(removed)
}

/// Text too large to convert on the UI thread is converted with `cell_text`
/// on the preparation worker; whether it keeps the row's cells is decided
/// here from its ends (`keeps_cells_by_ends`). `text` is handed to the
/// worker as it is, without a copy.
fn queue_bulk_insert(
    caret: &CellCaret,
    range: Range<usize>,
    text: String,
    source: PieceSource,
    buffer: &mut BufferState,
    view: &EditorViewState,
) -> TableOutcome {
    let last = text
        .chars()
        .next_back()
        .map(|ch| if matches!(ch, '\n' | '\r') { ' ' } else { ch });
    if keeps_cells_by_ends(caret.grid_row(), caret.column, range.clone(), last) {
        buffer.queue_cell_text_preparation(
            caret.at(range.start)..caret.at(range.end),
            text,
            caret.cursor,
            source,
            view.id,
        );
    }
    TableOutcome::Done { changed: false }
}
