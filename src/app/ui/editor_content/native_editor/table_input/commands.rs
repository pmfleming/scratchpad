//! The context menu's row and column commands on the grid table at the
//! caret (the rules are in `domain::markdown::table_commands`).
//!
//! A command acts only on a table that the view drew as a grid for the
//! current text and that the locator proves now, caught up with every edit
//! first; with a stale drawing, a failed read or a failed pin it does
//! nothing. Each command is one undo step, written with
//! `replace_with_prepared_text` (one validated multi-range replacement, line
//! endings as given).
//!
//! After a command the view's drawn grids are accepted for the new
//! revision: a command never moves the header line of the table it edits,
//! which is how a drawn table is identified, and a row command moves every
//! later table by its line delta, which the accepted drawing follows
//! (`PartedLayout::with_rows_moved`). So a second command, or a menu edit,
//! before the next frame acts on the text the first one left (proved again
//! by the locator), in this table or another, instead of being refused or
//! taken for plain text. The next frame lays the grids out again.
use super::joined::joined;
use super::navigation::{has_line_after, try_line_start};
use super::normalized;
use crate::app::domain::buffer::TextHistoryEvent;
use crate::app::domain::markdown::{
    CellIndex, CommandTarget, DocumentFences, GridTable, TableCommand, TableCommandSet,
};
use crate::app::domain::{BufferState, CharCursor, CursorRange, EditorViewState, PieceSource};
use std::ops::Range;
use std::sync::Arc;

/// The commands available at the view's caret, or `None` when the caret is
/// not in a grid table the view drew for the current text (the menu then
/// offers none).
pub(crate) fn table_commands_at_caret(
    buffer: &mut BufferState,
    view: &EditorViewState,
    fences: &mut DocumentFences,
) -> Option<TableCommandSet> {
    let (table, cell) = command_cell(buffer, view, fences)?;
    let terminated = has_line_after(&table, buffer.document().piece_tree());
    Some(TableCommand::available(&CommandTarget {
        table: &table,
        terminated,
        cell,
    }))
}

/// Applies `command` to the grid table at the view's caret, as one undo
/// step, and moves the caret into the cell the command names. False, with
/// nothing changed, if the command is not available there now.
pub(crate) fn apply_table_command(
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    fences: &mut DocumentFences,
    command: TableCommand,
) -> bool {
    let Some((table, cell)) = command_cell(buffer, view, fences) else {
        return false;
    };
    let tree = buffer.document().piece_tree();
    let target = CommandTarget {
        table: &table,
        terminated: has_line_after(&table, tree),
        cell,
    };
    let Some(edit) = command.edit(&target) else {
        return false;
    };
    let Some(start) = try_line_start(tree, table.first_line()) else {
        return false;
    };
    let lines_before = tree.metrics().newlines;
    let caret = start + edit.caret;
    if !replace_in_lines(buffer, view, table.lines(), start, edit.replacements, caret) {
        return false;
    }
    if let Some((_, parts)) = view.drawn_grids.take() {
        let delta =
            buffer.document().piece_tree().metrics().newlines as isize - lines_before as isize;
        let parts = if delta == 0 {
            parts
        } else {
            Arc::new(parts.with_rows_moved(table.first_line(), delta))
        };
        view.drawn_grids = Some((buffer.document_revision(), parts));
    }
    true
}

/// Applies `replacements` (ascending, in chars from char `start`, in the
/// lines `lines`) as one undo step and puts the caret at `caret`. False,
/// with nothing changed, if it fails.
pub(super) fn replace_in_lines(
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    lines: Range<usize>,
    start: usize,
    replacements: Vec<(Range<usize>, String)>,
    caret: usize,
) -> bool {
    let Some(previous) = view.cursor_range else {
        return false;
    };
    // Holding the (few) lines in memory lets the fence index classify each
    // edit without a rescan.
    let tree = buffer.document().piece_tree();
    let Ok(_rows) = tree.pin_lines(lines) else {
        return false;
    };
    let replacements = joined(replacements, |range| {
        tree.extract_range(start + range.start..start + range.end)
    });
    let replacements: Vec<_> = replacements
        .into_iter()
        .rev()
        .map(|(range, text)| (start + range.start..start + range.end, text))
        .collect();
    let next = CursorRange::one(CharCursor::new(caret));
    let document = buffer.document_mut();
    document.seal_history_group();
    let applied = document
        .replace_with_prepared_text(&replacements, (previous, Some(next)), PieceSource::Edit)
        .is_ok();
    document.seal_history_group();
    if applied {
        buffer.note_text_history_event(TextHistoryEvent::Edit);
        view.set_cursor_range_anchored(buffer, next);
    }
    applied
}

/// The table and cell of the view's caret, if the view drew that table as a
/// grid for the current text and the locator proves it now. A caret in the
/// delimiter row, or outside the pipes, counts as the nearest cell.
pub(super) fn command_cell(
    buffer: &mut BufferState,
    view: &EditorViewState,
    fences: &mut DocumentFences,
) -> Option<(Arc<GridTable>, CellIndex)> {
    if buffer.is_preparing_text() || buffer.is_loading_preview {
        return None;
    }
    let (revision, parts) = view.drawn_grids.as_ref()?;
    if *revision != buffer.document_revision() {
        return None;
    }
    let cursor = view.cursor_range?;
    fences.catch_up(buffer.document_mut());
    let tree = buffer.document().piece_tree();
    let line = tree.try_line_index_at_offset(cursor.primary.index).ok()?;
    let table = fences.table_at_line(tree, line)?;
    let drawn = parts
        .tables
        .iter()
        .any(|geometry| geometry.first_line == table.first_line());
    if !drawn {
        return None;
    }
    let local = cursor
        .primary
        .index
        .checked_sub(try_line_start(tree, line)?)?;
    let (row, caret) = normalized(&table, line - table.first_line(), local)?;
    let column = table.rows()[row].cell_at_char(caret)?;
    Some((table, CellIndex { row, column }))
}
