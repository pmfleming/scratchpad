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
    // The open menu asks in every frame: it does not wait for the disk.
    let caret = view.cursor_range?.primary.index;
    buffer.document().piece_tree().shown_position(caret)?;
    let (table, cell) = command_cell(buffer, view, fences)?;
    let terminated = has_line_after(&table, buffer.document().piece_tree());
    Some(TableCommand::available(&CommandTarget {
        table: &table,
        terminated,
        cell,
    }))
}

/// The table at the view's caret and the caret's column in it, for how the
/// table is shown: also one wider than the pane that right-to-left reading
/// order keeps as plain text until it is wrapped. `None` when the caret is in
/// no table.
pub(crate) fn shown_table_at_caret(
    buffer: &mut BufferState,
    view: &EditorViewState,
    fences: &mut DocumentFences,
) -> Option<(Arc<GridTable>, usize)> {
    let caret = view.cursor_range?.primary.index;
    buffer.document().piece_tree().shown_position(caret)?;
    if let Some((table, cell)) = command_cell(buffer, view, fences) {
        return Some((table, cell.column));
    }
    fences.catch_up(buffer.document_mut());
    let tree = buffer.document().piece_tree();
    let line = tree.try_line_index_at_offset(caret).ok()?;
    let table = fences.table_at_line(tree, line)?;
    let local = caret.checked_sub(try_line_start(tree, line)?)?;
    let (row, caret) = normalized(&table, line - table.first_line(), local)?;
    let column = table.rows()[row].cell_at_char(caret)?;
    Some((table, column))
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
    if let Some((column, inserted)) = command.changed_column(cell.column) {
        fences.catch_up(buffer.document_mut());
        let views = fences.views_mut();
        views.column_changed(table.first_line(), table.columns(), column, inserted);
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
    let edited = match (replacements.first(), replacements.last()) {
        (Some((first, _)), Some((last, _))) => start + first.start..start + last.end,
        _ => return false,
    };
    let Ok(_text) = tree.pin_range(edited) else {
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

#[cfg(test)]
mod tests {
    use super::{CharCursor, CursorRange, replace_in_lines};
    use crate::app::domain::{BufferState, EditorViewState, TextDocument};
    use crate::app::services::chunk_store::ImportContext;

    /// The end of the last row is a stored text of its own, without a line
    /// break, so that finding the rows does not read it. When it is lost, an
    /// edit of many rows, which copies them, is not made.
    #[test]
    fn an_edit_of_many_rows_needs_all_their_text() {
        const ROW: &str = "| 1 | 2 |";
        const ROWS: usize = 600;
        let rows = vec![ROW; ROWS].join("\n");
        // Text is stored in pieces of a power of two of bytes.
        let length = (1 << 20) + 3;
        let text = format!("{}\n{rows}", "x".repeat(length - rows.len() - 1));
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("table.md");
        std::fs::write(&path, &text).unwrap();
        for lost in [false, true] {
            let context = ImportContext::default();
            let (document, _) = TextDocument::import_utf8_file(&path, 0, &context).unwrap();
            let mut buffer = BufferState::new("table.md".into(), String::new(), None);
            *buffer.document_mut() = document;
            let mut view = EditorViewState::new(buffer.id);
            view.cursor_range = Some(CursorRange::one(CharCursor::new(0)));
            let tree = buffer.document_mut().piece_tree_mut();
            if lost {
                tree.lose_original_chunk_for_test(length - 1);
            }
            assert!(tree.pin_lines(1..ROWS + 1).is_ok(), "the rows are found");
            let start = length - rows.len();
            let ends = (1..=ROWS).map(|row| row * (ROW.len() + 1) - 1);
            let cells = ends.map(|end| (end..end, "  |".to_owned())).collect();
            let revision = buffer.document_revision();
            let made = replace_in_lines(&mut buffer, &mut view, 1..ROWS + 1, start, cells, 0);
            assert_eq!(made, !lost);
            assert_eq!(buffer.document_revision() == revision, lost);
            // Asked last: a failed read is remembered.
            let tree = buffer.document().piece_tree();
            assert_eq!(tree.pin_range(length - 1..length).is_err(), lost);
        }
    }
}
