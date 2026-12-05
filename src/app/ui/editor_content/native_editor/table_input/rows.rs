//! Tab, Shift+Tab and Enter: moving between cells (see the parent module
//! for the rules). Past the last cell they are plain for now.
use super::super::CursorRange;
use super::navigation::{caret_at, line_start, row_above, row_below};
use super::{CellCaret, TableOutcome};
use crate::app::domain::buffer::PieceTreeLite;
use crate::app::domain::markdown::{GridTable, cell_content};
use crate::app::domain::{BufferState, CharCursor, EditorViewState};

/// Tab (Shift+Tab, `backward`): the next (previous) cell, its content
/// selected.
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
            let selection = content_selection(table, row, column, buffer.document().piece_tree());
            view.set_cursor_range_anchored(buffer, selection);
            TableOutcome::Done { changed: false }
        }
        None => TableOutcome::Plain,
    }
}

/// Enter: the end of the content of the cell below.
pub(super) fn cell_below(
    caret: &CellCaret,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
) -> TableOutcome {
    let table = &caret.table;
    let Some(row) = row_below(table, caret.row) else {
        return TableOutcome::Plain;
    };
    let tree = buffer.document().piece_tree();
    let end = cell_content(&table.rows()[row], caret.column).map_or(0, |content| content.end);
    let cursor = caret_at(line_start(table, row, tree) + end);
    view.set_cursor_range_anchored(buffer, cursor);
    TableOutcome::Done { changed: false }
}

/// The content of cell `column` of row `row`, selected from its start to its
/// end; a caret for a blank cell.
fn content_selection(
    table: &GridTable,
    row: usize,
    column: usize,
    tree: &PieceTreeLite,
) -> CursorRange {
    let start = line_start(table, row, tree);
    let content = cell_content(&table.rows()[row], column).unwrap_or_default();
    CursorRange {
        primary: CharCursor::new(start + content.end),
        secondary: CharCursor::new(start + content.start),
    }
}
