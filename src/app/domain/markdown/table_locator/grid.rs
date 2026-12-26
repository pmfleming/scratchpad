//! A proven grid table and the strict rules that make a block of lines one.
use super::super::{TableCell, table_delimiter, table_row};
use super::rows::GridRows;
use crate::app::capacity_metrics;
use std::ops::Range;

/// Most rows a grid table may have, header and delimiter rows included.
pub(crate) const MAX_TABLE_ROWS: usize = 50_000;
/// Most columns a grid table may have.
pub(crate) const MAX_TABLE_COLUMNS: usize = 100;
/// Most cells (rows × columns) a grid table may have.
pub(crate) const MAX_TABLE_CELLS: usize = 200_000;
/// Most bytes of text a grid table may have, line breaks included.
pub(crate) const MAX_TABLE_BYTES: usize = 8 * 1024 * 1024;
/// A table with more rows, columns, cells or bytes than these is a grid,
/// but its first display and the commands that change every row may take
/// longer than a frame, which the status bar says (see
/// [`GridTable::may_be_slow`]).
const SMOOTH_ROWS: usize = 5_000;
const SMOOTH_COLUMNS: usize = 32;
const SMOOTH_CELLS: usize = 20_000;
const SMOOTH_BYTES: usize = 1024 * 1024;
/// Most bytes one row may have: a longer line is in no grid table.
pub(crate) const MAX_ROW_BYTES: usize = 8 * 1024;
/// Most rows an edit may put into a table that stays the same table: more
/// are read as any new table is.
const MAX_SPLICED_ROWS: usize = 64;

/// One row of a grid table: its line's text and cells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GridRow {
    /// The line without its line ending (`\n`, or `\r\n`).
    text: String,
    /// The line ends with `\r` before its `\n`.
    crlf: bool,
    /// The cells between the pipes, as char and byte ranges into `text`. The
    /// row starts with the opening pipe and ends with the closing pipe, so
    /// cell `k` ends where cell `k + 1` starts, less one pipe.
    cells: Vec<TableCell>,
}

impl GridRow {
    /// The row in `line` (without its `\n`), if it is a strict row: a pipe
    /// first and last, with nothing around them, and at least one cell.
    #[must_use]
    pub(crate) fn parse(line: &str) -> Option<Self> {
        let (text, crlf) = match line.strip_suffix('\r') {
            Some(text) => (text, true),
            None => (line, false),
        };
        if !(text.starts_with('|') && text.ends_with('|')) {
            return None;
        }
        let row = table_row(text).filter(|row| row.has_outer_pipes())?;
        Some(Self {
            text: text.to_owned(),
            crlf,
            cells: row.cells,
        })
    }

    /// Stands for a row that is still to be read.
    fn unread() -> Self {
        Self {
            text: String::new(),
            crlf: false,
            cells: Vec::new(),
        }
    }

    #[must_use]
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    #[must_use]
    pub(crate) fn cells(&self) -> &[TableCell] {
        &self.cells
    }

    /// The text of cell `column`, as written (padding included).
    #[must_use]
    pub(crate) fn cell_text(&self, column: usize) -> Option<&str> {
        let cell = self.cells.get(column)?;
        self.text.get(cell.bytes.clone())
    }

    /// Chars of the line without its line ending.
    #[must_use]
    pub(crate) fn char_len(&self) -> usize {
        self.cells.last().map_or(0, |cell| cell.chars.end + 1)
    }

    /// The line ends with `\r\n`.
    #[must_use]
    pub(crate) fn crlf(&self) -> bool {
        self.crlf
    }

    /// The cell holding line-local char `column`: a position from just after
    /// a cell's opening pipe to just before its closing pipe (both included).
    #[must_use]
    pub(crate) fn cell_at_char(&self, column: usize) -> Option<usize> {
        self.cells
            .iter()
            .position(|cell| cell.chars.start <= column && column <= cell.chars.end)
    }

    /// Bytes of the line and its line break (one byte, two for CRLF). The
    /// table takes one off for a last row that ends the document without a
    /// line feed. An edit that changes that adds or takes away the empty line
    /// behind the table, for which the locator reads the table again.
    pub(super) fn bytes(&self) -> usize {
        self.line_bytes() + 1
    }

    /// Bytes of the line without its `\n`, which [`MAX_ROW_BYTES`] is about.
    pub(super) fn line_bytes(&self) -> usize {
        self.text.len() + usize::from(self.crlf)
    }

    pub(super) fn charged_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.text.capacity()
            + self.cells.capacity() * std::mem::size_of::<TableCell>()
    }
}

/// A table shown as a grid: a table (see `find`) whose every line is a strict
/// row with the same number of cells, within the caps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GridTable {
    first_line: usize,
    rows: GridRows,
    columns: usize,
    bytes: usize,
}

impl GridTable {
    /// The table of `rows` starting at document line `first_line`, header row
    /// and delimiter row first, if they make a grid table. `terminated`: the
    /// last line has a line feed after it (it does not end the document).
    pub(in crate::app::domain::markdown) fn from_rows(
        first_line: usize,
        rows: Vec<GridRow>,
        terminated: bool,
    ) -> Option<Self> {
        capacity_metrics::record_markdown_parse_lines(rows.len());
        if !(2..=MAX_TABLE_ROWS).contains(&rows.len()) {
            return None;
        }
        let columns = rows.first()?.cells.len();
        let bytes = rows
            .iter()
            .map(GridRow::bytes)
            .sum::<usize>()
            .saturating_sub(usize::from(!terminated));
        let fits = |row: &GridRow| row.cells.len() == columns && row.line_bytes() <= MAX_ROW_BYTES;
        let grid = rows.iter().all(fits)
            && table_delimiter(&rows.get(1)?.text).is_some()
            && within_caps(rows.len(), columns, bytes);
        grid.then(|| Self {
            first_line,
            rows: GridRows::new(rows, columns),
            columns,
            bytes,
        })
    }

    /// [`Self::from_rows`] of `lines`, each without its `\n`.
    #[cfg(test)]
    pub(in crate::app::domain::markdown) fn from_lines(
        first_line: usize,
        lines: &[&str],
        terminated: bool,
    ) -> Option<Self> {
        let rows = lines
            .iter()
            .map(|line| GridRow::parse(line))
            .collect::<Option<Vec<_>>>()?;
        Self::from_rows(first_line, rows, terminated)
    }

    /// Whether an edit that replaced the document lines `edited` with as
    /// many and `delta` more changed body rows alone, and few enough, to
    /// keep the rest of the table ([`Self::splice`]).
    pub(super) fn can_splice(&self, edited: &Range<usize>, delta: isize) -> bool {
        let lines = self.lines();
        let new = edited.len().saturating_add_signed(delta);
        edited.start >= lines.start + 2
            && edited.end <= lines.end
            && edited.len().max(new) <= MAX_SPLICED_ROWS
            && within_caps(
                self.rows.len().saturating_add_signed(delta),
                self.columns,
                0,
            )
    }

    /// Puts rows still to be read ([`Self::replace_row`]) in the place of the
    /// rows at the document lines `edited`: as many and `delta` more.
    pub(super) fn splice(&mut self, edited: &Range<usize>, delta: isize) {
        let rows = edited.start - self.first_line..edited.end - self.first_line;
        let new = edited.len().saturating_add_signed(delta);
        let removed: usize = self.rows.range(rows.clone()).map(GridRow::bytes).sum();
        let unread = GridRow::unread();
        self.bytes = (self.bytes + new * unread.bytes()).saturating_sub(removed);
        self.rows.splice(rows, std::iter::repeat_n(unread, new));
    }

    /// Replaces the row at document line `line` with `text`, after an edit
    /// that changed only that line. False, with the table unchanged, if the
    /// line no longer keeps the table a grid.
    pub(super) fn replace_row(&mut self, line: usize, text: &str) -> bool {
        capacity_metrics::record_markdown_parse_lines(1);
        let Some(index) = line.checked_sub(self.first_line) else {
            return false;
        };
        let (Some(old), Some(new)) = (self.rows.get(index), GridRow::parse(text)) else {
            return false;
        };
        let bytes = self.bytes - old.bytes() + new.bytes();
        let fits = new.cells.len() == self.columns
            && bytes <= MAX_TABLE_BYTES
            && (index != 1 || table_delimiter(&new.text).is_some());
        if fits {
            self.rows.replace(index, new);
            self.bytes = bytes;
        }
        fits
    }

    /// Document line of the header row.
    #[must_use]
    pub(crate) fn first_line(&self) -> usize {
        self.first_line
    }

    /// Document lines of the table.
    #[must_use]
    pub(crate) fn lines(&self) -> Range<usize> {
        self.first_line..self.first_line + self.rows.len()
    }

    /// The rows: header, delimiter, then body rows.
    #[must_use]
    pub(crate) fn rows(&self) -> &GridRows {
        &self.rows
    }

    /// The row at document line `line`.
    #[must_use]
    pub(crate) fn row_at_line(&self, line: usize) -> Option<&GridRow> {
        self.rows.get(line.checked_sub(self.first_line)?)
    }

    #[must_use]
    pub(crate) fn columns(&self) -> usize {
        self.columns
    }

    /// Bytes of the table's text, line breaks included.
    #[must_use]
    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }

    /// Whether the table stays a grid with `cell` bytes more in every row,
    /// `delimiter` in the delimiter row, for one more column.
    #[must_use]
    pub(crate) fn has_room_for_column(&self, cell: usize, delimiter: usize) -> bool {
        let rows = self.rows.len();
        let bytes = self.bytes + cell * (rows - 1) + delimiter;
        within_caps(rows, self.columns + 1, bytes)
            && self.rows.longest() + cell <= MAX_ROW_BYTES
            && self.rows[1].line_bytes() + delimiter <= MAX_ROW_BYTES
    }

    /// Whether the table is so large that working in it may be slow.
    #[must_use]
    pub(crate) fn may_be_slow(&self) -> bool {
        // The delimiter row is no row to the user.
        let rows = self.rows.len() - 1;
        rows > SMOOTH_ROWS
            || self.columns > SMOOTH_COLUMNS
            || rows * self.columns > SMOOTH_CELLS
            || self.bytes > SMOOTH_BYTES
    }

    pub(super) fn shift(&mut self, delta: isize) {
        self.first_line = self.first_line.saturating_add_signed(delta);
    }

    pub(super) fn charged_bytes(&self) -> usize {
        std::mem::size_of::<Self>() + self.rows.charged_bytes()
    }
}

/// Whether a grid table may have this many rows, columns and bytes.
#[must_use]
pub(crate) fn within_caps(rows: usize, columns: usize, bytes: usize) -> bool {
    (2..=MAX_TABLE_ROWS).contains(&rows)
        && (1..=MAX_TABLE_COLUMNS).contains(&columns)
        && rows * columns <= MAX_TABLE_CELLS
        && bytes <= MAX_TABLE_BYTES
}
