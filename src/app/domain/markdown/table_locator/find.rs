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
use super::grid::{GridRow, GridTable, MAX_TABLE_BYTES, MAX_TABLE_ROWS};
use super::lines::{Kind, Lines};
use crate::app::domain::markdown::table::{delimiter_cells, row_cells};
use std::ops::Range;

/// Most lines between a table's header and the boundary above it.
pub(super) const MAX_CONTEXT_LINES: usize = 100;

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
    /// The first line it did not examine.
    pub(super) end: usize,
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
/// a pipe, down to the end of its run of such lines, or of the table that
/// holds it (as far as line `until`).
pub(super) fn region(lines: &mut Lines<'_>, line: usize, until: usize) -> Region {
    let mut region = Region {
        grids: Vec::new(),
        end: line,
    };
    let Some(paragraph) = paragraph_above(lines, line, MAX_TABLE_ROWS + MAX_CONTEXT_LINES) else {
        region.end = pipe_run_end(lines, line, until);
        return region;
    };
    let (mut place, mut at) = (Place::Open, paragraph);
    while at < lines.count() && (at <= line || (at <= until && lines.kind(at) == Kind::Pipe)) {
        place = after(lines, place, at);
        if place == Place::Table {
            let grid = grid_at(lines, at - 1);
            place = Place::Open;
            at = match &grid {
                Some(table) => table.lines().end,
                None => table_end(lines, at + 1, until),
            };
            let near = |table: &GridTable| table.first_line() <= paragraph + MAX_CONTEXT_LINES;
            let found = grid.filter(near);
            region
                .grids
                .extend(found.map(|table| Found { table, paragraph }));
        } else {
            at += 1;
        }
    }
    region.end = at.max(line + 1);
    region
}

/// The first line of the paragraph `header` is in now, if a table that
/// starts there still does: no line above makes it part of another table.
pub(super) fn paragraph_of(lines: &mut Lines<'_>, header: usize) -> Option<usize> {
    let paragraph = paragraph_above(lines, header, MAX_CONTEXT_LINES + 1)?;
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
            at = table_end(lines, at, header + 1);
            if at > header {
                return false;
            }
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
/// the document's start). `None` if there is none that near, or a line on the
/// way is not decided.
fn paragraph_above(lines: &mut Lines<'_>, line: usize, reach: usize) -> Option<usize> {
    for above in (line.saturating_sub(reach)..line).rev() {
        match lines.kind(above) {
            Kind::Boundary => return Some(above + 1),
            Kind::Unknown => return None,
            Kind::Pipe | Kind::LonePipe | Kind::Text | Kind::Underline | Kind::Weak => {}
        }
    }
    (line <= reach).then_some(0)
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
fn grid_at(lines: &mut Lines<'_>, header: usize) -> Option<GridTable> {
    let mut rows = Vec::new();
    let mut bytes = 0;
    let mut line = header;
    while line < lines.count() && rows.len() < MAX_TABLE_ROWS {
        let Some(row) = lines.row(line).and_then(GridRow::parse) else {
            break;
        };
        bytes += row.text().len();
        if bytes > MAX_TABLE_BYTES {
            return None;
        }
        rows.push(row);
        line += 1;
    }
    if !ends_at(lines, line) {
        return None;
    }
    let terminated = line < lines.count();
    GridTable::from_rows(header, rows, terminated)
}

/// The end of the table that has line `from`, no further than `until`.
fn table_end(lines: &mut Lines<'_>, from: usize, until: usize) -> usize {
    (from..until)
        .find(|&line| ends_at(lines, line))
        .unwrap_or(from.max(until))
}

/// The end of the run of lines that start with a pipe from `line` on.
fn pipe_run_end(lines: &mut Lines<'_>, line: usize, until: usize) -> usize {
    let run: Range<usize> = line + 1..until;
    run.clone()
        .find(|&line| lines.kind(line) != Kind::Pipe)
        .unwrap_or(run.end.max(run.start))
}
