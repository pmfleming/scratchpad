//! Caret movement inside a grid table: Left, Right, word movement, Home,
//! End, Up and Down (see the parent module for the rules).
use super::super::CursorRange;
use super::super::word_boundary::{word_left_in, word_right_in};
use super::{CellCaret, Motion, TableOutcome};
use crate::app::domain::buffer::PieceTreeLite;
use crate::app::domain::markdown::{GridTable, cell_content};
use crate::app::domain::{BufferState, CharCursor, EditorViewState};

/// Where a table rule moves the caret.
pub(super) enum Step {
    To(CursorRange),
    /// Leaves the table: plain movement for the same key from this caret.
    PlainFrom(CursorRange),
    /// Leaves the table: plain movement from the caret as it is.
    Plain,
    Stay,
}

pub(super) fn take_step(
    step: Step,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
) -> TableOutcome {
    match step {
        Step::To(cursor) => {
            view.set_cursor_range_anchored(buffer, cursor);
            TableOutcome::Done { changed: false }
        }
        Step::PlainFrom(cursor) => TableOutcome::PlainFrom(cursor),
        Step::Plain => TableOutcome::Plain,
        Step::Stay => TableOutcome::Done { changed: false },
    }
}

pub(super) fn motion(caret: &CellCaret, motion: Motion, tree: &PieceTreeLite) -> Step {
    match motion {
        Motion::Left { word } => left(caret, word, tree),
        Motion::Right { word } => right(caret, word, tree),
        Motion::Up => match row_above(caret.row) {
            Some(row) => same_column(caret, row, tree).map_or(Step::Stay, Step::To),
            None if caret.table.first_line() > 0 => Step::Plain,
            None => Step::Stay,
        },
        Motion::Down => match row_below(&caret.table, caret.row) {
            Some(row) => same_column(caret, row, tree).map_or(Step::Stay, Step::To),
            None if has_line_after(&caret.table, tree) => Step::Plain,
            None => Step::Stay,
        },
        Motion::Home | Motion::End => {
            let Some(content) = cell_content(caret.grid_row(), caret.column) else {
                return Step::Stay;
            };
            let local = if motion == Motion::Home {
                content.start
            } else {
                content.end
            };
            Step::To(caret_at(caret.at(local)))
        }
    }
}

fn left(caret: &CellCaret, word: bool, tree: &PieceTreeLite) -> Step {
    if !caret.selection.is_empty() && !word {
        return Step::To(caret_at(caret.at(caret.selection.start)));
    }
    let cell = caret.cell();
    if caret.caret > cell.start {
        let target = if word {
            let chars: Vec<char> = caret.grid_row().text().chars().collect();
            word_left_in(&chars, caret.caret).max(cell.start)
        } else {
            caret.caret - 1
        };
        return Step::To(caret_at(caret.at(target)));
    }
    let table = &caret.table;
    let previous = if caret.column > 0 {
        Some((caret.row, caret.column - 1))
    } else {
        row_above(caret.row).map(|row| (row, table.columns() - 1))
    };
    match previous {
        Some((row, column)) => {
            let end = table.rows()[row].cells()[column].chars.end;
            line_start(table, row, tree).map_or(Step::Stay, |start| Step::To(caret_at(start + end)))
        }
        None if table.first_line() > 0 => Step::PlainFrom(caret_at(caret.line_start)),
        None => Step::Stay,
    }
}

fn right(caret: &CellCaret, word: bool, tree: &PieceTreeLite) -> Step {
    if !caret.selection.is_empty() && !word {
        return Step::To(caret_at(caret.at(caret.selection.end)));
    }
    let cell = caret.cell();
    if caret.caret < cell.end {
        let target = if word {
            let chars: Vec<char> = caret.grid_row().text().chars().collect();
            word_right_in(&chars, caret.caret).min(cell.end)
        } else {
            caret.caret + 1
        };
        return Step::To(caret_at(caret.at(target)));
    }
    let table = &caret.table;
    let next = if caret.column + 1 < table.columns() {
        Some((caret.row, caret.column + 1))
    } else {
        row_below(table, caret.row).map(|row| (row, 0))
    };
    match next {
        Some((row, column)) => {
            let cell = table.rows()[row].cells()[column].chars.start;
            line_start(table, row, tree)
                .map_or(Step::Stay, |start| Step::To(caret_at(start + cell)))
        }
        None if has_line_after(table, tree) => {
            Step::PlainFrom(caret_at(caret.at(caret.grid_row().char_len())))
        }
        None => Step::Stay,
    }
}

/// The caret in the same column of row `row`, as far from the cell's start
/// as it is now, but not past the end of the target cell's content. `None`
/// if the row's line cannot be read.
fn same_column(caret: &CellCaret, row: usize, tree: &PieceTreeLite) -> Option<CursorRange> {
    let table = &caret.table;
    let offset = caret.caret.saturating_sub(caret.cell().start);
    let target = &table.rows()[row];
    let start = target.cells()[caret.column].chars.start;
    let limit = cell_content(target, caret.column).map_or(start, |content| content.end);
    Some(caret_at(
        line_start(table, row, tree)? + (start + offset).min(limit),
    ))
}

/// The row above `row`, skipping the delimiter row.
pub(super) fn row_above(row: usize) -> Option<usize> {
    match row {
        0 => None,
        2 => Some(0),
        row => Some(row - 1),
    }
}

/// The row below `row`, skipping the delimiter row.
pub(super) fn row_below(table: &GridTable, row: usize) -> Option<usize> {
    let below = if row == 0 { 2 } else { row + 1 };
    (below < table.rows().len()).then_some(below)
}

/// Whether a line follows the table's last row.
pub(super) fn has_line_after(table: &GridTable, tree: &PieceTreeLite) -> bool {
    table.lines().end <= tree.metrics().newlines
}

/// Document char where row `row` of `table` starts. Finding it reads the
/// text around the line's start, which may not be in memory: `None` (the
/// rule then does nothing) if it cannot be read.
pub(super) fn line_start(table: &GridTable, row: usize, tree: &PieceTreeLite) -> Option<usize> {
    try_line_start(tree, table.first_line() + row)
}

/// Document char where document line `line` starts, read with its text
/// pinned; `None` if that text cannot be read.
pub(super) fn try_line_start(tree: &PieceTreeLite, line: usize) -> Option<usize> {
    tree.try_line_info(line).ok().map(|info| info.start_char)
}

pub(super) fn caret_at(index: usize) -> CursorRange {
    CursorRange::one(CharCursor::new(index))
}
