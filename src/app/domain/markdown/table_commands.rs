//! Row and column commands on a grid table: insert a row above or below,
//! insert a column left or right, delete a row, delete a column.
//!
//! A command is planned from the proven table alone ([`GridTable`], as the
//! locator returned it for the current text) and comes back as replacements
//! of the table's text, so the caller applies it as one multi-range edit
//! (one undo step). The rules:
//!
//! - A new row has the table's cell count, each cell two spaces, like a row
//!   added with Tab or Enter, and the line ending of the row it follows (of
//!   the row before that when it follows an unterminated last row). A row
//!   cannot be inserted above the header row, which would become a body
//!   row; "below" the header row inserts the first body row, under the
//!   delimiter row.
//! - A new column adds a cell to every row, so the table stays a strict
//!   grid: two spaces in the header and body rows, and `---` in the
//!   delimiter row, spaced like the delimiter cell beside it.
//! - The header row, the delimiter row and the only column cannot be
//!   deleted. Deleting the last body row leaves a header-only table, which
//!   is still a grid.
//! - A command that would take the table over a cap (rows, columns, cells,
//!   bytes, or bytes of a row) is not available: it is never applied and then
//!   shown as source.
//! - The caret goes into the new row's or column's cell, between its two
//!   spaces. After a deletion it goes to the end of the content of the
//!   neighbouring cell: in the row below (else above; the header row for the
//!   first body row), or the column to the right (else to the left).
use super::cell_edit::{cell_content, empty_row, empty_row_caret, empty_row_len};
use super::table_locator::{GridTable, within_caps};
use std::ops::Range;

/// A command of the editor's context menu on the grid table at the caret.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TableCommand {
    InsertRowAbove,
    InsertRowBelow,
    InsertColumnLeft,
    InsertColumnRight,
    DeleteRow,
    DeleteColumn,
}

/// A cell of a table: its row (header 0, delimiter 1, then body rows) and
/// column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellIndex {
    pub(crate) row: usize,
    pub(crate) column: usize,
}

/// What a command acts on.
#[derive(Clone, Copy, Debug)]
pub struct CommandTarget<'a> {
    pub(crate) table: &'a GridTable,
    /// A line follows the table's last row (it ends with a line ending).
    pub(crate) terminated: bool,
    /// The caret's cell; never in the delimiter row.
    pub(crate) cell: CellIndex,
}

/// A command's edit of the table's text. Offsets are chars from the start
/// of the table's first line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TableCommandEdit {
    /// In ascending order, not overlapping.
    pub(crate) replacements: Vec<(Range<usize>, String)>,
    /// Where the caret goes, in the text after the edit.
    pub(crate) caret: usize,
}

/// The commands available on one cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TableCommandSet(u8);

impl TableCommandSet {
    #[must_use]
    pub(crate) fn contains(self, command: TableCommand) -> bool {
        self.0 & command.bit() != 0
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// What a command does, once it is known to be available.
#[derive(Clone, Copy)]
enum Plan {
    /// A new row after row `after`.
    InsertRow {
        after: usize,
    },
    /// A new column right (or left) of the caret's column.
    InsertColumn {
        right: bool,
    },
    DeleteRow,
    DeleteColumn,
}

impl TableCommand {
    /// The column this command adds (true) or takes away (false) at a cell of
    /// column `column`; `None` for a row command.
    #[must_use]
    pub(crate) fn changed_column(self, column: usize) -> Option<(usize, bool)> {
        match self {
            Self::InsertColumnLeft => Some((column, true)),
            Self::InsertColumnRight => Some((column + 1, true)),
            Self::DeleteColumn => Some((column, false)),
            Self::InsertRowAbove | Self::InsertRowBelow | Self::DeleteRow => None,
        }
    }

    pub(crate) const ALL: [Self; 6] = [
        Self::InsertRowAbove,
        Self::InsertRowBelow,
        Self::InsertColumnLeft,
        Self::InsertColumnRight,
        Self::DeleteRow,
        Self::DeleteColumn,
    ];

    /// The commands available on `target`'s cell.
    #[must_use]
    pub(crate) fn available(target: &CommandTarget<'_>) -> TableCommandSet {
        TableCommandSet(
            Self::ALL
                .into_iter()
                .filter(|command| command.plan(target).is_some())
                .fold(0, |set, command| set | command.bit()),
        )
    }

    /// The edit this command makes on `target`, or `None` if it is not
    /// available there.
    #[must_use]
    pub(crate) fn edit(self, target: &CommandTarget<'_>) -> Option<TableCommandEdit> {
        let plan = self.plan(target)?;
        let starts = row_starts(target.table, target.terminated);
        Some(match plan {
            Plan::InsertRow { after } => insert_row(target, &starts, after),
            Plan::InsertColumn { right } => insert_column(target, &starts, right),
            Plan::DeleteRow => delete_row(target, &starts),
            Plan::DeleteColumn => delete_column(target, &starts),
        })
    }

    fn bit(self) -> u8 {
        1 << self as u8
    }

    /// The plan, if the command is available: its rows exist and the table
    /// stays within the caps (checked without building any text).
    fn plan(self, target: &CommandTarget<'_>) -> Option<Plan> {
        let CommandTarget {
            table,
            terminated,
            cell,
        } = *target;
        let (rows, columns) = (table.rows().len(), table.columns());
        if cell.row >= rows || cell.row == 1 || cell.column >= columns {
            return None;
        }
        match self {
            Self::InsertRowAbove | Self::InsertRowBelow => {
                let after = if self == Self::InsertRowAbove {
                    cell.row.checked_sub(1).filter(|row| *row >= 1)?
                } else {
                    cell.row.max(1)
                };
                let added = empty_row_len(columns) + row_ending(table, after, terminated).len();
                within_caps(rows + 1, columns, table.bytes() + added)
                    .then_some(Plan::InsertRow { after })
            }
            Self::InsertColumnLeft | Self::InsertColumnRight => {
                let delimiter = delimiter_cell(table, cell.column).len();
                let right = self == Self::InsertColumnRight;
                table
                    .has_room_for_column(NEW_CELL.len(), delimiter)
                    .then_some(Plan::InsertColumn { right })
            }
            Self::DeleteRow => (cell.row >= 2).then_some(Plan::DeleteRow),
            Self::DeleteColumn => (columns > 1).then_some(Plan::DeleteColumn),
        }
    }
}

/// A new header or body cell with the pipe that closes it.
const NEW_CELL: &str = "  |";

/// The line ending of a row inserted after row `after`: that row's, or,
/// when it is the last row and ends the document unterminated, the ending
/// of the row before it.
fn row_ending(table: &GridTable, after: usize, terminated: bool) -> &'static str {
    let rows = table.rows();
    let model = if after + 1 < rows.len() || terminated {
        rows.get(after)
    } else {
        after.checked_sub(1).and_then(|row| rows.get(row))
    };
    if model.is_some_and(|row| row.crlf()) {
        "\r\n"
    } else {
        "\n"
    }
}

/// The delimiter cell of a new column, with its closing pipe: `---`, with a
/// space before (after) it when the delimiter cell of `column` has one.
fn delimiter_cell(table: &GridTable, column: usize) -> &'static str {
    let model = table
        .rows()
        .get(1)
        .and_then(|row| row.cell_text(column))
        .unwrap_or_default();
    let blank = [' ', '\t'];
    match (model.starts_with(blank), model.ends_with(blank)) {
        (false, false) => "---|",
        (true, false) => " ---|",
        (false, true) => "--- |",
        (true, true) => " --- |",
    }
}

/// Where each row starts, in chars from the start of the table, and where
/// the line after the table starts (the table's length when unterminated).
fn row_starts(table: &GridTable, terminated: bool) -> Vec<usize> {
    let rows = table.rows();
    let mut starts = Vec::with_capacity(rows.len() + 1);
    let mut start = 0;
    starts.push(start);
    for (index, row) in rows.iter().enumerate() {
        let ending = if index + 1 < rows.len() || terminated {
            1 + usize::from(row.crlf())
        } else {
            0
        };
        start += row.char_len() + ending;
        starts.push(start);
    }
    starts
}

/// The line-local char at the end of the content of cell `column` of row
/// `row`.
fn content_end(table: &GridTable, row: usize, column: usize) -> usize {
    let grid_row = &table.rows()[row];
    cell_content(grid_row, column)
        .map_or(grid_row.cells()[column].chars.start, |content| content.end)
}

fn insert_row(target: &CommandTarget<'_>, starts: &[usize], after: usize) -> TableCommandEdit {
    let table = target.table;
    let ending = row_ending(table, after, target.terminated);
    let at = starts[after] + table.rows()[after].char_len();
    TableCommandEdit {
        replacements: vec![(at..at, format!("{ending}{}", empty_row(table.columns())))],
        caret: at + ending.len() + empty_row_caret(target.cell.column),
    }
}

fn delete_row(target: &CommandTarget<'_>, starts: &[usize]) -> TableCommandEdit {
    let table = target.table;
    let row = target.cell.row;
    let rows = table.rows().len();
    let range = if row + 1 < rows || target.terminated {
        starts[row]..starts[row + 1]
    } else {
        // The unterminated last row goes with the line ending before it.
        starts[row - 1] + table.rows()[row - 1].char_len()
            ..starts[row] + table.rows()[row].char_len()
    };
    let caret = if row + 1 < rows {
        starts[row + 1] + content_end(table, row + 1, target.cell.column) - range.len()
    } else {
        let above = if row == 2 { 0 } else { row - 1 };
        starts[above] + content_end(table, above, target.cell.column)
    };
    TableCommandEdit {
        replacements: vec![(range, String::new())],
        caret,
    }
}

fn insert_column(target: &CommandTarget<'_>, starts: &[usize], right: bool) -> TableCommandEdit {
    let table = target.table;
    let column = target.cell.column;
    let delimiter = delimiter_cell(table, column);
    let mut replacements = Vec::with_capacity(table.rows().len());
    let mut caret = 0;
    let mut inserted = 0;
    for (index, row) in table.rows().iter().enumerate() {
        let cell = &row.cells()[column].chars;
        let at = starts[index] + if right { cell.end + 1 } else { cell.start };
        let text = if index == 1 { delimiter } else { NEW_CELL };
        if index == target.cell.row {
            caret = at + inserted + 1;
        }
        inserted += text.len();
        replacements.push((at..at, text.to_owned()));
    }
    TableCommandEdit {
        replacements,
        caret,
    }
}

fn delete_column(target: &CommandTarget<'_>, starts: &[usize]) -> TableCommandEdit {
    let table = target.table;
    let CellIndex { row, column } = target.cell;
    let neighbour = if column + 1 < table.columns() {
        column + 1
    } else {
        column - 1
    };
    let mut replacements = Vec::with_capacity(table.rows().len());
    let mut removed_before = 0;
    for (index, grid_row) in table.rows().iter().enumerate() {
        let cell = &grid_row.cells()[column].chars;
        let range = starts[index] + cell.start..starts[index] + cell.end + 1;
        if index < row || (index == row && neighbour > column) {
            removed_before += range.len();
        }
        replacements.push((range, String::new()));
    }
    TableCommandEdit {
        replacements,
        caret: starts[row] + content_end(table, row, neighbour) - removed_before,
    }
}
