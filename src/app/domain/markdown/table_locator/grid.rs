//! A proven grid table and the strict rules that make a block of lines one.
use super::super::{TableCell, table_delimiter, table_row};
use crate::app::capacity_metrics;
use std::ops::Range;

/// Most rows a grid table may have, header and delimiter rows included.
pub(crate) const MAX_TABLE_ROWS: usize = 100;
/// Most columns a grid table may have.
pub(crate) const MAX_TABLE_COLUMNS: usize = 8;
/// Most cells (rows × columns) a grid table may have.
pub(crate) const MAX_TABLE_CELLS: usize = 320;
/// Most bytes of text a grid table may have, line breaks included.
pub(crate) const MAX_TABLE_BYTES: usize = 8 * 1024;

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
    /// line feed; edits that change that change the line count, which the
    /// locator answers by reading the table again.
    fn bytes(&self) -> usize {
        self.text.len() + usize::from(self.crlf) + 1
    }

    fn charged_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.text.capacity()
            + self.cells.capacity() * std::mem::size_of::<TableCell>()
    }
}

/// A table shown as a grid: a whole block of lines (a blank line or the
/// start of the document above it, a blank line or the end below it) whose
/// first line is a header row, second a delimiter row, and every line a
/// strict row with the same number of cells, within the caps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GridTable {
    first_line: usize,
    rows: Vec<GridRow>,
    columns: usize,
    bytes: usize,
}

impl GridTable {
    /// The table in `lines` (each without its `\n`) starting at document
    /// line `first_line`, if those lines make a grid table. `terminated`:
    /// the last line has a line feed after it (it does not end the document).
    pub(in crate::app::domain::markdown) fn from_lines(
        first_line: usize,
        lines: &[&str],
        terminated: bool,
    ) -> Option<Self> {
        capacity_metrics::record_markdown_parse_lines(lines.len());
        if !(2..=MAX_TABLE_ROWS).contains(&lines.len()) {
            return None;
        }
        let rows = lines
            .iter()
            .map(|line| GridRow::parse(line))
            .collect::<Option<Vec<_>>>()?;
        let columns = rows.first()?.cells.len();
        let table = Self {
            first_line,
            bytes: rows
                .iter()
                .map(GridRow::bytes)
                .sum::<usize>()
                .saturating_sub(usize::from(!terminated)),
            rows,
            columns,
        };
        table.within_caps().then_some(table)
    }

    fn within_caps(&self) -> bool {
        (1..=MAX_TABLE_COLUMNS).contains(&self.columns)
            && self.columns * self.rows.len() <= MAX_TABLE_CELLS
            && self.bytes <= MAX_TABLE_BYTES
            && self.rows.iter().all(|row| row.cells.len() == self.columns)
            && self
                .rows
                .get(1)
                .is_some_and(|row| table_delimiter(&row.text).is_some())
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
            self.rows[index] = new;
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
    pub(crate) fn rows(&self) -> &[GridRow] {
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

    pub(super) fn shift(&mut self, delta: isize) {
        self.first_line = self.first_line.saturating_add_signed(delta);
    }

    pub(super) fn charged_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.rows.iter().map(GridRow::charged_bytes).sum::<usize>()
            + (self.rows.capacity() - self.rows.len()) * std::mem::size_of::<GridRow>()
    }
}

/// Spaces and tabs only (or nothing): a line that ends a block.
pub(super) fn is_blank(line: &str) -> bool {
    line.bytes()
        .all(|byte| matches!(byte, b' ' | b'\t' | b'\r'))
}

/// Most chars (besides a `\r` before its `\n`) the blank line around a grid
/// may hold. A read beyond the slice takes in 64 chars more than a table may
/// hold, so it always sees the whole of such a line with its line break;
/// longer blank lines keep the table plain source. Whether a block is a grid
/// then follows from the document alone, not from how much of it a lookup's
/// slice held, and so does a cached "not a grid".
pub(super) const MAX_BOUNDARY_CHARS: usize = 62;

/// Whether `line`, blank, may end a grid's block (see [`MAX_BOUNDARY_CHARS`]).
pub(super) fn is_short_boundary(line: &str) -> bool {
    line.strip_suffix('\r').unwrap_or(line).len() <= MAX_BOUNDARY_CHARS
}
