//! Finds the tables of a document as GitHub Flavored Markdown defines them.
//!
//! A table starts at a paragraph's line that a delimiter row with as many
//! cells follows; the paragraph's lines above it stay a paragraph. It runs
//! up to a blank line or the start of another block, whatever its lines
//! hold. As in GitHub's parser, a delimiter row that does not fit the line
//! above it rules out tables for the rest of its paragraph.
//!
//! Which lines those are depends on what came before: a delimiter row
//! inside a table is just a row. So the finder goes up from a line to one
//! that ends every paragraph and table (its *boundary*, at most
//! [`MAX_CONTEXT_LINES`] lines above a table's header) and reads forward
//! from there.
//!
//! Finding a table and drawing it are separate questions: a table whose
//! rows are not all strict, or that is over a cap, is found, and so hides
//! any "table" inside it, but is not a [`GridTable`].
//!
//! The finder judges lines by their text and assumes they are top-level
//! Markdown. Code, HTML blocks, list items and quotes are the fence index's
//! to rule out: a grid is shown only when all its lines are known to be
//! outside them. Where those above it are not (the end of an HTML comment, say)
//! its paragraph is read again from below them.
use super::grid::{
    GridRow, GridTable, MAX_ROW_BYTES, MAX_TABLE_BYTES, MAX_TABLE_ROWS, within_caps,
};
use super::lines::{Kind, Lines};
use super::tableless::{Reason, TablelessRun, Unbounded, long_paragraph, without_boundary};
use crate::app::domain::markdown::table::{delimiter_cells, row_cells};
use std::ops::Range;

/// Most lines between a table's header and the boundary above it.
pub(super) const MAX_CONTEXT_LINES: usize = 100;

/// Most lines between a line of a table and the boundary above it.
pub(super) const MAX_LINES_ABOVE: usize = MAX_TABLE_ROWS + MAX_CONTEXT_LINES;

/// Most bytes looked at between a line and the boundary above it: more than
/// a table and the lines between its header and that boundary may have (of a
/// longer line than a row its start alone is read).
pub(super) const MAX_BYTES_ABOVE: usize = MAX_TABLE_BYTES + MAX_CONTEXT_LINES * MAX_ROW_BYTES;

/// A grid table and the lines that decided it.
pub(super) struct Found {
    pub(super) table: GridTable,
    /// The first line of the paragraph it starts in, the line after the
    /// boundary: the table depends on the lines from the boundary to the one
    /// after the table.
    pub(super) paragraph: usize,
}

/// What [`region`] found.
pub(super) struct Region {
    pub(super) grids: Vec<Found>,
    /// Lines that are in no other grid.
    pub(super) examined: Range<usize>,
    /// Lines in no grid, as long as what makes them so stays as it is.
    pub(super) tableless: Vec<TablelessRun>,
}

/// Why the table at a header is no grid.
enum NoGrid {
    /// See [`Reason`].
    Lasting(Reason),
    /// Any edit of it may make it one.
    Unsure,
}

/// Where the lines read so far leave the next one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// No paragraph or table is open.
    Open,
    /// The line before is a paragraph's.
    Paragraph,
    /// So it is, and the paragraph can hold no table any more.
    RuledOut,
    /// The line before is a delimiter row: it and the one above start a table.
    Table,
}

/// Finds the tables from the boundary above `line`, a line that starts with
/// a pipe, down to the end of the table that holds it, or of its run of such
/// lines (as far as line `until`).
pub(super) fn region(lines: &mut Lines<'_>, line: usize, until: usize) -> Region {
    let paragraph = match paragraph_to_search(lines, line) {
        Ok(paragraph) => paragraph,
        Err(run) => return Region::of(run),
    };
    let mut region = Region {
        grids: Vec::new(),
        examined: paragraph..line,
        tableless: Vec::new(),
    };
    let (mut place, mut at, mut whole) = (Place::Open, paragraph, true);
    let goes_on = |lines: &mut Lines<'_>, at: usize| {
        at < lines.count() && (at <= line || (at <= until && lines.kind(at) == Kind::Pipe))
    };
    while whole && goes_on(lines, at) {
        place = after(lines, place, at);
        at += 1;
        if place == Place::Table {
            place = Place::Open;
            (at, whole) = region.add_table(lines, at - 2, paragraph);
        }
    }
    if place == Place::Paragraph && at > until {
        at -= 1; // the line below it, not looked at, may make it a header
    }
    region.examined.end = at.max(line + 1);
    region
}

/// The first line of the paragraph above `line` that a table may start in,
/// or the run around `line` that is known to hold none.
fn paragraph_to_search(lines: &mut Lines<'_>, line: usize) -> Result<usize, TablelessRun> {
    let paragraph = paragraph_above(lines, line, MAX_LINES_ABOVE)
        .map_err(|above| without_boundary(lines, line, above))?;
    long_paragraph(lines, paragraph, line).map_or(Ok(paragraph), Err)
}

impl Region {
    /// One that is `run` alone.
    fn of(run: TablelessRun) -> Self {
        Self {
            grids: Vec::new(),
            examined: run.lines.clone(),
            tableless: vec![run],
        }
    }

    /// Adds the table whose header is line `header`, in the paragraph from
    /// line `paragraph`. Returns its end, as [`table_end`] does.
    fn add_table(
        &mut self,
        lines: &mut Lines<'_>,
        header: usize,
        paragraph: usize,
    ) -> (usize, bool) {
        let table = match grid_at(lines, header) {
            Ok(table) => table,
            Err(reason) => {
                let (end, whole) = table_end(lines, header + 2);
                if let NoGrid::Lasting(mut reason) = reason {
                    if let Reason::Bytes { over, .. } = &mut reason {
                        let bytes: usize = (header..end).map(|line| lines.bytes(line) + 1).sum();
                        *over = bytes.saturating_sub(MAX_TABLE_BYTES + 2);
                    }
                    let lines = header..end;
                    self.tableless.push(TablelessRun { lines, reason });
                }
                return (end, whole);
            }
        };
        let end = table.lines().end;
        if header <= paragraph + MAX_CONTEXT_LINES {
            self.grids.push(Found { table, paragraph });
        }
        (end, true)
    }
}

/// The first line of the paragraph `header` is in now, if a table that
/// starts there still does: no line above makes it part of another table.
pub(in crate::app::domain::markdown) fn paragraph_of(
    lines: &mut Lines<'_>,
    header: usize,
) -> Option<usize> {
    let paragraph = paragraph_above(lines, header, MAX_CONTEXT_LINES + 1).ok()?;
    (header <= paragraph + MAX_CONTEXT_LINES && starts_from(lines, paragraph, header))
        .then_some(paragraph)
}

/// Whether the lines from `first` on, which starts a block, leave `header`
/// the line of a paragraph that a table may start at.
pub(super) fn starts_from(lines: &mut Lines<'_>, first: usize, header: usize) -> bool {
    let (mut place, mut at) = (Place::Open, first);
    while at <= header {
        place = after(lines, place, at);
        at += 1;
        if place == Place::Table {
            let end = (at..=header).find(|&line| ends_at(lines, line));
            let Some(end) = end else {
                return false;
            };
            at = end;
            place = Place::Open;
        }
    }
    place == Place::Paragraph
}

/// Whether a table whose last row is above `line` ends there.
pub(super) fn ends_at(lines: &mut Lines<'_>, line: usize) -> bool {
    line >= lines.count() || lines.kind(line).ends_table() == Some(true)
}

/// The line after the nearest boundary at most `reach` lines above `line` (0 at
/// the document's start), or why there is none that near.
fn paragraph_above(lines: &mut Lines<'_>, line: usize, reach: usize) -> Result<usize, Unbounded> {
    let first = line.saturating_sub(reach);
    let mut bytes = 0;
    for above in (first..line).rev() {
        match lines.kind(above) {
            Kind::Boundary => return Ok(above + 1),
            Kind::Unknown => return Err(Unbounded::Undecided(above + 1)),
            Kind::Pipe | Kind::LonePipe | Kind::Text | Kind::Underline | Kind::Weak => {}
        }
        bytes += lines.bytes(above);
        if bytes > MAX_BYTES_ABOVE {
            return Err(Unbounded::TooFar(above));
        }
    }
    if line <= reach {
        Ok(0)
    } else {
        Err(Unbounded::TooFar(first))
    }
}

/// Where line `at` leaves the next one, after a line that left it at `place`.
fn after(lines: &mut Lines<'_>, place: Place, at: usize) -> Place {
    let kind = lines.kind(at);
    match (place, kind) {
        (Place::Paragraph, Kind::Pipe | Kind::Text) => with_delimiter(lines, at),
        (
            Place::Open | Place::Table,
            Kind::Pipe | Kind::LonePipe | Kind::Text | Kind::Underline,
        ) => Place::Paragraph,
        (Place::Paragraph | Place::RuledOut, Kind::LonePipe | Kind::Weak | Kind::Unknown)
        | (Place::RuledOut, Kind::Pipe | Kind::Text) => place,
        (_, Kind::Boundary | Kind::Underline | Kind::Weak | Kind::Unknown) => Place::Open,
    }
}

/// Where line `at` of a paragraph leaves the next one: it starts a table with
/// the line before it if it is a delimiter row with as many cells. A line
/// too long to count its cells does not fit.
fn with_delimiter(lines: &mut Lines<'_>, at: usize) -> Place {
    let Some(cells) = lines.row(at).and_then(delimiter_cells) else {
        return Place::Paragraph;
    };
    if lines.row(at - 1).map(row_cells) == Some(cells) {
        Place::Table
    } else {
        Place::RuledOut
    }
}

/// The grid table whose header is line `header`, if the table there is one.
fn grid_at(lines: &mut Lines<'_>, header: usize) -> Result<GridTable, NoGrid> {
    let mut rows = Vec::new();
    let mut bytes = 0;
    let mut line = header;
    while line < lines.count() && rows.len() < MAX_TABLE_ROWS {
        let Some(row) = lines.row(line).and_then(GridRow::parse) else {
            break;
        };
        bytes += row.bytes();
        // The last line of the document may have no line break.
        if bytes > MAX_TABLE_BYTES + 1 {
            let (over, last) = (0, header);
            return Err(NoGrid::Lasting(Reason::Bytes { over, last }));
        }
        rows.push(row);
        line += 1;
    }
    if !ends_at(lines, line) {
        let reason = if rows.len() < MAX_TABLE_ROWS {
            let columns = rows.first().map_or(0, |row| row.cells().len());
            Reason::Row { line, columns }
        } else {
            Reason::Size
        };
        return Err(NoGrid::Lasting(reason));
    }
    if let Some(reason) = lasting_flaw(header, &rows) {
        return Err(NoGrid::Lasting(reason));
    }
    let terminated = line < lines.count();
    GridTable::from_rows(header, rows, terminated).ok_or(NoGrid::Unsure)
}

/// What keeps the strict rows of a table from being a grid, whatever is typed
/// in the others.
fn lasting_flaw(header: usize, rows: &[GridRow]) -> Option<Reason> {
    let columns = rows.first()?.cells().len();
    let ragged = rows.iter().position(|row| row.cells().len() != columns);
    match ragged {
        Some(row) => Some(Reason::Row {
            line: header + row,
            columns,
        }),
        None => (!within_caps(rows.len(), columns, 0)).then_some(Reason::Size),
    }
}

/// The end of the table that has line `from`, and whether that is where it
/// ends: a longer one than any grid is followed only so far.
fn table_end(lines: &mut Lines<'_>, from: usize) -> (usize, bool) {
    let until = from.saturating_add(MAX_LINES_ABOVE);
    let mut bytes = 0;
    for line in from..until {
        if ends_at(lines, line) {
            return (line, true);
        }
        bytes += lines.bytes(line);
        if bytes > MAX_BYTES_ABOVE {
            return (line + 1, false);
        }
    }
    (until, false)
}
