//! Caret movement inside a grid table: Left, Right, word movement, Home,
//! End, Up and Down (see the parent module for the rules).
use super::super::CursorRange;
use super::super::characters::{boundary_at, next_in, previous_in};
use super::super::tall_lines::CellRows;
use super::super::word_boundary::{word_left_in, word_right_in};
use super::{CellCaret, DrawnRows, Motion, TableOutcome};
use crate::app::domain::buffer::PieceTreeLite;
use crate::app::domain::markdown::{GridTable, cell_content};
use crate::app::domain::{BufferState, CharCursor, EditorViewState};
use std::ops::Range;

/// Where a table rule moves the caret.
pub(super) enum Step {
    To(CursorRange),
    Stay,
}

impl From<Option<CursorRange>> for Step {
    /// `None` (the target could not be read, or there is none): stay.
    fn from(target: Option<CursorRange>) -> Self {
        target.map_or(Self::Stay, Self::To)
    }
}

pub(super) fn take_step(
    step: Step,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
) -> TableOutcome {
    if let Step::To(cursor) = step {
        view.set_cursor_range_anchored(buffer, cursor);
    }
    TableOutcome::Done { changed: false }
}

pub(super) fn motion(caret: &CellCaret, motion: Motion, tree: &PieceTreeLite) -> Step {
    match motion {
        Motion::Left { word } => left(caret, word, tree),
        Motion::Right { word } => right(caret, word, tree),
        Motion::Up => match row_above(caret.row) {
            Some(row) => same_column(caret, row, tree).into(),
            None => line_above(&caret.table)
                .and_then(|line| column_in_line(caret, line, tree))
                .into(),
        },
        Motion::Down => match row_below(&caret.table, caret.row) {
            Some(row) => same_column(caret, row, tree).into(),
            None => line_below(&caret.table, tree)
                .and_then(|line| column_in_line(caret, line, tree))
                .into(),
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

/// Up and Down where the caret's cell, or the one it moves to, has several
/// rows: the caret there, and the x to keep. `None` where the rule for plain
/// rows applies.
pub(super) fn by_rows(
    caret: &CellCaret,
    motion: Motion,
    drawn: &DrawnRows<'_>,
    goal: Option<f32>,
    tree: &PieceTreeLite,
) -> Option<(CursorRange, f32)> {
    let (down, next) = match motion {
        Motion::Down => (true, row_below(&caret.table, caret.row)),
        Motion::Up => (false, row_above(caret.row)),
        _ => return None,
    };
    let base = drawn.char_offset_base;
    let local = CharCursor {
        index: caret.at(caret.caret).checked_sub(base)?,
        prefer_next_row: caret.cursor.primary.prefer_next_row,
    };
    let cell = CellRows::at(drawn.tall, local.index)?;
    let laid_out = next
        .and_then(|next| next.checked_sub(cell.table.first_row))
        .filter(|next| *next < cell.table.row_count());
    let step = cell.step(local.to_egui_ccursor(), down, laid_out, goal)?;
    let row = if step.next { next? } else { caret.row };
    let line = line_start(&caret.table, row, tree)?;
    let content = cell_content(caret.table.rows().get(row)?, caret.column);
    let end = content.map_or(base + step.cell.start, |content| line + content.end);
    let to = base + step.to.index.0;
    let to = CharCursor {
        index: to.min(end),
        prefer_next_row: step.to.prefer_next_row && to <= end,
    };
    Some((CursorRange::one(to), step.x))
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
            previous_in(caret.grid_row().text(), caret.caret).max(cell.start)
        };
        return Step::To(caret_in_cell(caret.at(target)));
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
            line_start(table, row, tree)
                .map(|start| caret_at(start + end))
                .into()
        }
        None => line_above(table)
            .and_then(|line| try_line_content(tree, line))
            .map(|content| caret_at(content.end))
            .into(),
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
            next_in(caret.grid_row().text(), caret.caret).min(cell.end)
        };
        return Step::To(caret_in_cell(caret.at(target)));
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
                .map(|start| caret_at(start + cell))
                .into()
        }
        None => line_below(table, tree)
            .and_then(|line| try_line_start(tree, line))
            .map(caret_at)
            .into(),
    }
}

/// The document line before the table's header, if there is one.
fn line_above(table: &GridTable) -> Option<usize> {
    table.first_line().checked_sub(1)
}

/// The document line after the table's last row (the delimiter row of a
/// header-only table), if there is one.
fn line_below(table: &GridTable, tree: &PieceTreeLite) -> Option<usize> {
    has_line_after(table, tree).then_some(table.lines().end)
}

/// The caret on document line `line` (outside the table) as far from the
/// line's start as it is from its row's start, at most at the end of the
/// line's content (before its line ending). `None` if the line cannot be
/// read.
fn column_in_line(caret: &CellCaret, line: usize, tree: &PieceTreeLite) -> Option<CursorRange> {
    let content = try_line_content(tree, line)?;
    Some(caret_at((content.start + caret.caret).min(content.end)))
}

/// Document chars of line `line`'s content: from its start to before its
/// line ending (LF or CRLF). `None` if that text cannot be read.
fn try_line_content(tree: &PieceTreeLite, line: usize) -> Option<Range<usize>> {
    let info = tree.try_line_info(line).ok()?;
    let start = info.start_char;
    let end = start + info.char_len;
    let mut tail = String::new();
    for span in tree.try_spans_for_range(end.saturating_sub(2).max(start)..end) {
        tail.push_str(&span.ok()?.text);
    }
    // As plain End finds a line's content end.
    let content = tail.strip_suffix('\n').unwrap_or(&tail);
    let content = content.strip_suffix('\r').unwrap_or(content);
    Some(start..end - (tail.len() - content.len()))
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
    let index = line_start(table, row, tree)? + (start + offset).min(limit);
    Some(caret_at(boundary_at(tree, index)))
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

/// The caret at `index` after a step sideways in a cell: between two rows of
/// a wrapped cell it is at the start of the lower one, as in wrapped text.
fn caret_in_cell(index: usize) -> CursorRange {
    CursorRange::one(CharCursor {
        index,
        prefer_next_row: true,
    })
}

pub(super) fn caret_at(index: usize) -> CursorRange {
    CursorRange::one(CharCursor::new(index))
}
