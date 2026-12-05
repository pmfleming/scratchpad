//! Tab, Shift+Tab and Enter: moving between cells, and adding a row at the
//! end of the table (see the parent module for the rules).
use super::super::{CursorRange, editing};
use super::navigation::{
    caret_at, has_line_after, line_start, row_above, row_below, try_line_start,
};
use super::{CellCaret, TableOutcome};
use crate::app::domain::buffer::PieceTreeLite;
use crate::app::domain::markdown::{
    GridTable, MAX_TABLE_BYTES, MAX_TABLE_CELLS, MAX_TABLE_ROWS, cell_content, empty_row,
    empty_row_caret,
};
use crate::app::domain::{BufferState, CharCursor, EditorViewState, PieceSource};
use std::borrow::Cow;

/// Tab (Shift+Tab, `backward`): the next (previous) cell, its content
/// selected; Tab in the last cell adds a row.
pub(super) fn next_cell(
    caret: &CellCaret,
    backward: bool,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
) -> TableOutcome {
    let table = &caret.table;
    let last_column = table.columns() - 1;
    let target = if backward {
        if caret.column > 0 {
            Some((caret.row, caret.column - 1))
        } else {
            Some(row_above(caret.row).map_or((caret.row, 0), |row| (row, last_column)))
        }
    } else if caret.column < last_column {
        Some((caret.row, caret.column + 1))
    } else {
        row_below(table, caret.row).map(|row| (row, 0))
    };
    match target {
        Some((row, column)) => {
            if let Some(selection) =
                content_selection(table, row, column, buffer.document().piece_tree())
            {
                view.set_cursor_range_anchored(buffer, selection);
            }
            TableOutcome::Done { changed: false }
        }
        None => add_row(caret, 0, buffer, view),
    }
}

/// Enter: the end of the content of the cell below; on the last row, a new
/// row.
pub(super) fn cell_below(
    caret: &CellCaret,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
) -> TableOutcome {
    let table = &caret.table;
    let Some(row) = row_below(table, caret.row) else {
        return add_row(caret, caret.column, buffer, view);
    };
    let tree = buffer.document().piece_tree();
    let end = cell_content(&table.rows()[row], caret.column).map_or(0, |content| content.end);
    if let Some(start) = line_start(table, row, tree) {
        view.set_cursor_range_anchored(buffer, caret_at(start + end));
    }
    TableOutcome::Done { changed: false }
}

/// The content of cell `column` of row `row`, selected from its start to its
/// end; a caret for a blank cell. `None` if the row's line cannot be read.
fn content_selection(
    table: &GridTable,
    row: usize,
    column: usize,
    tree: &PieceTreeLite,
) -> Option<CursorRange> {
    let start = line_start(table, row, tree)?;
    let content = cell_content(&table.rows()[row], column).unwrap_or_default();
    Some(CursorRange {
        primary: CharCursor::new(start + content.end),
        secondary: CharCursor::new(start + content.start),
    })
}

/// Adds an empty row after the table's last row, as one undo step, with the
/// caret in column `column` of the new row. If the row would take the table
/// over a cap, the caret leaves the table below instead.
fn add_row(
    caret: &CellCaret,
    column: usize,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
) -> TableOutcome {
    let table = &caret.table;
    let tree = buffer.document().piece_tree();
    let ending = row_ending(table, tree);
    let row = empty_row(table.columns());
    let rows = table.rows().len() + 1;
    let fits = rows <= MAX_TABLE_ROWS
        && rows * table.columns() <= MAX_TABLE_CELLS
        && table.bytes() + row.len() + ending.len() <= MAX_TABLE_BYTES;
    if !fits {
        return leave_below(caret, ending, buffer, view);
    }
    let Some(at) = end_of_table(table, tree) else {
        return TableOutcome::Done { changed: false };
    };
    let next = caret_at(at + ending.chars().count() + empty_row_caret(column));
    insert_lines(caret, at, &format!("{ending}{row}"), next, buffer, view)
}

/// The full table's fallback for Tab and Enter: the caret goes to the line
/// below the table, which is added (an empty last line) when the table ends
/// the document.
fn leave_below(
    caret: &CellCaret,
    ending: &str,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
) -> TableOutcome {
    let table = &caret.table;
    let tree = buffer.document().piece_tree();
    if has_line_after(table, tree) {
        if let Some(below) = try_line_start(tree, table.lines().end) {
            view.set_cursor_range_anchored(buffer, caret_at(below));
        }
        return TableOutcome::Done { changed: false };
    }
    let Some(at) = end_of_table(table, tree) else {
        return TableOutcome::Done { changed: false };
    };
    let next = caret_at(at + ending.chars().count());
    insert_lines(caret, at, ending, next, buffer, view)
}

/// Inserts `text` (whole lines after the table) at document char `at` as one
/// undo step of its own, and moves the caret to `next`. The last row stays
/// pinned meanwhile, so the fence index classifies the new lines without a
/// rescan.
fn insert_lines(
    caret: &CellCaret,
    at: usize,
    text: &str,
    next: CursorRange,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
) -> TableOutcome {
    let last = caret.table.lines().end - 1;
    let Ok(_row) = buffer.document().piece_tree().pin_lines(last..last) else {
        return TableOutcome::Done { changed: false };
    };
    buffer.document_mut().seal_history_group();
    let applied = editing::apply_replacement(
        buffer,
        &caret.cursor,
        at..at,
        Cow::Borrowed(text),
        next,
        PieceSource::Edit,
    );
    buffer.document_mut().seal_history_group();
    if !applied {
        return TableOutcome::Done { changed: false };
    }
    view.set_cursor_range_anchored(buffer, next);
    TableOutcome::Done { changed: true }
}

/// The line ending a new row takes: the last row's, or, when the last row
/// ends the document unterminated, the row's before it.
fn row_ending(table: &GridTable, tree: &PieceTreeLite) -> &'static str {
    let rows = table.rows();
    let terminated = has_line_after(table, tree);
    let model = if terminated {
        rows.last()
    } else {
        rows.len().checked_sub(2).and_then(|index| rows.get(index))
    };
    if model.is_some_and(|row| row.crlf()) {
        "\r\n"
    } else {
        "\n"
    }
}

/// Document char at the end of the table's last row, before its line ending;
/// `None` if that row's line cannot be read.
fn end_of_table(table: &GridTable, tree: &PieceTreeLite) -> Option<usize> {
    let last = table.rows().len() - 1;
    let char_len = table.rows()[last].char_len();
    Some(line_start(table, last, tree)? + char_len)
}
