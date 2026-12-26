//! "Make this a table": turns lines the user points at into a Markdown table
//! that Scratchpad draws as a grid, and that every Markdown program reads as
//! a table.
//!
//! The user says what is a table, and the text is changed to say so too:
//! nothing is remembered beside it. The rules:
//!
//! - The lines are the selected ones if the selection holds more than one,
//!   without the blank lines around and between them; else the run of lines
//!   with a pipe around the caret's, up to the start of another block.
//! - If one of them is a delimiter row, the line before it is the header,
//!   and lines above that are left alone. A delimiter row with nothing above
//!   it gets an empty header. Without one, the first line is the header and
//!   a delimiter row is added.
//! - Every row gets its outer pipes and as many cells as the longest row
//!   has; a line without a pipe is a row of one cell. No text is removed but
//!   blanks at the ends of the rows and blank lines between them.
//! - A blank line is added above unless a blank line or another block is
//!   there, and below unless the table ends there already.
//! - Lines in code or HTML, indented lines of a list item or a quote, and
//!   lines that would not make a grid (over a cap) are refused.
//!
//! "Make this plain text" is the opposite ([`plain_text`]): it puts a
//! backslash before the first pipe of the delimiter row, which leaves every
//! Markdown program a paragraph that reads the same. "Make this a table"
//! takes that backslash away again.
use super::cell_edit::empty_row;
use super::table::{delimiter_cells, row_cells, table_delimiter};
use super::table_locator::{
    AwaitedText, GridRow, GridTable, Kind, Lines, MAX_TABLE_ROWS, look_around,
};
use super::{FenceIndex, FenceLayoutKey, FenceState};
use crate::app::domain::buffer::PieceTreeLite;
use std::ops::Range;

/// The lines the user points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PointedLines {
    Caret(usize),
    Selected(Range<usize>),
}

/// What "Make this a table" can do with the lines pointed at.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum MakeTable {
    /// They hold a pipe, but cannot become a grid.
    Refused,
    Possible(MadeTable),
}

/// The edit that makes the table.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct MadeTable {
    /// The document lines it replaces text in.
    pub(crate) lines: Range<usize>,
    /// Ascending, disjoint.
    pieces: Vec<Piece>,
}

/// One replacement, in chars from the start of the first line.
#[derive(Debug, PartialEq, Eq)]
struct Piece {
    range: Range<usize>,
    text: String,
    /// Text put before what stands at its place: a caret there moves behind.
    leads: bool,
}

impl MadeTable {
    /// The replacements, in chars from the start of the first line of
    /// [`Self::lines`]: ascending and disjoint.
    pub(crate) fn into_replacements(self) -> Vec<(Range<usize>, String)> {
        let pieces = self.pieces.into_iter();
        pieces.map(|piece| (piece.range, piece.text)).collect()
    }

    /// Where a caret at char `at` from the start of the first line goes.
    pub(crate) fn moved(&self, at: usize) -> usize {
        let mut moved = at;
        for piece in &self.pieces {
            let Range { start, end } = piece.range;
            if start > at || (start == at && !piece.leads) {
                break;
            }
            moved = moved + piece.text.chars().count() - (end.min(at) - start);
        }
        moved
    }

    fn push(&mut self, range: Range<usize>, text: String, leads: bool) {
        if !(range.is_empty() && text.is_empty()) {
            self.pieces.push(Piece { range, text, leads });
        }
    }
}

/// The edit that makes the text of `table` no table.
#[must_use]
pub(crate) fn plain_text(table: &GridTable) -> MadeTable {
    let mut made = MadeTable {
        lines: table.lines(),
        pieces: Vec::new(),
    };
    let mut start = 0;
    for row in table.rows().iter() {
        // A body row that looks like the delimiter row would make a table of
        // the rows around it.
        if table_delimiter(row.text()).is_some() {
            made.push(start..start, ESCAPE.to_owned(), true);
        }
        start += row.char_len() + usize::from(row.crlf()) + 1;
    }
    made
}

/// What the command can do with `pointed`; `None` when there is no pipe
/// there, or its text cannot be read.
#[must_use]
pub(crate) fn make_table(
    tree: &PieceTreeLite,
    fences: &FenceIndex,
    pointed: &PointedLines,
) -> Option<MakeTable> {
    make_table_awaiting(tree, fences, pointed, None)
}

fn make_table_awaiting(
    tree: &PieceTreeLite,
    fences: &FenceIndex,
    pointed: &PointedLines,
    awaited: Option<&mut AwaitedText>,
) -> Option<MakeTable> {
    let near = match pointed {
        PointedLines::Caret(line) => *line,
        PointedLines::Selected(lines) => lines.start,
    };
    look_around(tree, near, awaited, |lines| {
        let pointed = pointed_lines(lines, pointed)?;
        let edit = Rows::read(lines, pointed).and_then(|rows| rows.into_table(lines, fences));
        Some(edit.map_or(MakeTable::Refused, MakeTable::Possible))
    })
}

/// Whether "Make this a table" can change the lines pointed at, as the open
/// menu asks in every frame: worked out once for the same text and lines.
#[derive(Default)]
pub(crate) struct Makeable {
    answer: Option<(MakeableKey, Option<bool>)>,
    awaited: AwaitedText,
}

#[derive(PartialEq, Eq)]
struct MakeableKey {
    revision: u64,
    pointed: PointedLines,
    fences: FenceLayoutKey,
}

impl Makeable {
    /// See [`make_table`]; `revision` is that of the text in `tree`. Lines
    /// that are not in memory yet count as ones that cannot be a table.
    pub(crate) fn get(
        &mut self,
        (tree, revision): (&PieceTreeLite, u64),
        fences: &FenceIndex,
        pointed: PointedLines,
    ) -> Option<bool> {
        let key = MakeableKey {
            revision,
            pointed,
            fences: fences.layout_key(0..usize::MAX),
        };
        if let Some((_, answer)) = self.answer.as_ref().filter(|(of, _)| *of == key) {
            return *answer;
        }
        self.awaited.missing = false;
        let made = make_table_awaiting(tree, fences, &key.pointed, Some(&mut self.awaited));
        if self.awaited.missing {
            return Some(false);
        }
        self.awaited = AwaitedText::default();
        let answer = made.map(|made| made != MakeTable::Refused);
        self.answer = Some((key, answer));
        answer
    }
}

/// Most lines looked at: a table's rows, each with a blank line after it.
const MAX_LINES: usize = 2 * MAX_TABLE_ROWS;

/// The lines `pointed` names, if one of them holds a pipe. More than a
/// table may have if there are.
fn pointed_lines(lines: &mut Lines<'_>, pointed: &PointedLines) -> Option<Range<usize>> {
    match pointed {
        PointedLines::Selected(selected) => {
            let within = selected.start..selected.end.min(selected.start + MAX_LINES);
            within
                .into_iter()
                .any(|line| holds_pipe(lines, line))
                .then(|| selected.clone())
        }
        PointedLines::Caret(line) => {
            if !holds_pipe(lines, *line) {
                return None;
            }
            let row = |lines: &mut Lines<'_>, line: usize| {
                holds_pipe(lines, line) && lines.kind(line) != Kind::Boundary
            };
            let first = (line.saturating_sub(MAX_LINES)..*line)
                .rev()
                .take_while(|&above| row(lines, above))
                .last();
            let end = (line + 1..line + 1 + MAX_LINES).find(|&below| !row(lines, below));
            Some(first.unwrap_or(*line)..end.unwrap_or(line + 1 + MAX_LINES))
        }
    }
}

fn holds_pipe(lines: &mut Lines<'_>, line: usize) -> bool {
    lines.row(line).is_some_and(|text| {
        let text = text.trim_matches(BLANKS);
        let text = plain_delimiter(text).unwrap_or(text);
        row_cells(text) != 1 || text.starts_with('|')
    })
}

const BLANKS: [char; 3] = [' ', '\t', '\r'];
const ESCAPE: &str = "\\";

/// The delimiter row that `content` was before [`plain_text`].
fn plain_delimiter(content: &str) -> Option<&str> {
    let row = content.strip_prefix(ESCAPE)?;
    (row.starts_with('|') && delimiter_cells(row).is_some()).then_some(row)
}

/// One line that becomes a row.
struct Source {
    /// Its char length, line feed aside.
    chars: usize,
    ends_with_cr: bool,
    /// Chars of blanks before its content.
    indent: usize,
    /// Chars before its content: the blanks, and the backslash of a delimiter
    /// row made plain text.
    lead: usize,
    content: String,
    line: usize,
}

impl Source {
    fn read(text: &str, line: usize) -> Self {
        let indented = text.trim_start_matches(BLANKS);
        let indent = text.len() - indented.len();
        let written = indented.trim_end_matches(BLANKS);
        let content = plain_delimiter(written).unwrap_or(written);
        Self {
            chars: text.chars().count(),
            ends_with_cr: text.ends_with('\r'),
            indent,
            lead: indent + written.len() - content.len(),
            content: content.to_owned(),
            line,
        }
    }

    fn is_blank(&self) -> bool {
        self.content.is_empty()
    }

    /// What goes before and after the content to make it a strict row of
    /// `columns` cells, each missing one written `missing`.
    fn completed(&self, columns: usize, missing: &str) -> (&'static str, String) {
        let content = self.content.as_str();
        let before = if content.starts_with('|') { "" } else { "| " };
        let closed = content == "|" || (content.ends_with('|') && !content.ends_with("\\|"));
        let mut after = String::from(if closed { "" } else { " |" });
        after.push_str(&missing.repeat(columns.saturating_sub(row_cells(content))));
        (before, after)
    }
}

/// The lines that become the table, blank ones between them included.
struct Rows {
    sources: Vec<Source>,
    /// The index of the delimiter row, if there is one.
    delimiter: Option<usize>,
    ending: &'static str,
}

impl Rows {
    fn read(lines: &mut Lines<'_>, pointed: Range<usize>) -> Option<Self> {
        if pointed.len() > MAX_LINES {
            return None;
        }
        let mut crlf = false;
        let mut sources = Vec::with_capacity(pointed.len());
        for line in pointed {
            let text = lines.row(line)?;
            crlf |= text.ends_with('\r');
            sources.push(Source::read(text, line));
        }
        while sources.last().is_some_and(Source::is_blank) {
            sources.pop();
        }
        let delimiter = sources
            .iter()
            .position(|row| delimiter_cells(&row.content).is_some());
        let above = &sources[..delimiter.unwrap_or(sources.len())];
        // The header: the last row above the delimiter row, or the first.
        let mut rows = above.iter().enumerate().filter(|(_, row)| !row.is_blank());
        let header = match delimiter {
            Some(_) => rows.next_back(),
            None => rows.next(),
        };
        let first = header.map_or(delimiter, |(index, _)| Some(index))?;
        sources.drain(..first);
        Some(Self {
            sources,
            delimiter: delimiter.map(|index| index - first),
            ending: if crlf { "\r\n" } else { "\n" },
        })
    }

    /// The edit, if the lines are top-level text and the rows make a grid.
    fn into_table(self, lines: &mut Lines<'_>, fences: &FenceIndex) -> Option<MadeTable> {
        let first = self.sources.first()?.line;
        let end = first + self.sources.len();
        if !self.sources.iter().all(|row| may_leave(fences, row)) {
            return None;
        }
        let blank_above = first > 0 && !stands_apart(lines, fences, first);
        let blank_below = end < lines.count() && lines.kind(end).ends_table() != Some(true);
        let columns = self
            .sources
            .iter()
            .map(|row| row_cells(&row.content))
            .max()?;
        let mut made = Making {
            table: MadeTable {
                lines: first..end,
                pieces: Vec::new(),
            },
            rows: Vec::with_capacity(self.sources.len() + 1),
            columns: columns.max(1),
            ending: self.ending,
            start: 0,
        };
        let last = self.sources.len() - 1;
        for (index, row) in self.sources.iter().enumerate() {
            let place = RowPlace {
                blank_above: index == 0 && blank_above,
                header_missing: index == 0 && self.delimiter == Some(0),
                delimiter_missing: index == 0 && self.delimiter.is_none(),
                is_delimiter: self.delimiter == Some(index),
                blank_below: index == last && blank_below,
            };
            made.add(row, &place);
        }
        made.finish()
    }
}

/// What a row is in its table, and what is missing around it.
struct RowPlace {
    blank_above: bool,
    header_missing: bool,
    delimiter_missing: bool,
    is_delimiter: bool,
    blank_below: bool,
}

/// A table being made row by row.
struct Making {
    table: MadeTable,
    /// The rows it will have.
    rows: Vec<String>,
    columns: usize,
    ending: &'static str,
    /// Chars from the start of the first line to the row being added.
    start: usize,
}

impl Making {
    fn add(&mut self, row: &Source, place: &RowPlace) {
        let start = self.start;
        self.start += row.chars + 1;
        if row.is_blank() {
            self.table.push(start..self.start, String::new(), false);
            return;
        }
        let missing = match (place.is_delimiter, row.content.contains(' ')) {
            (false, _) => "  |",
            (true, true) => " --- |",
            (true, false) => "---|",
        };
        let (opening, closing) = row.completed(self.columns, missing);
        let mut before = String::new();
        if place.blank_above {
            before.push_str(self.ending);
        }
        if place.header_missing {
            let header = empty_row(self.columns);
            before.push_str(&header);
            before.push_str(self.ending);
            self.rows.push(header);
        }
        before.push_str(opening);
        self.rows.push(format!("{opening}{}{closing}", row.content));
        let mut after = closing;
        if place.delimiter_missing {
            let delimiter = format!("|{}", " --- |".repeat(self.columns));
            after.push_str(self.ending);
            after.push_str(&delimiter);
            self.rows.push(delimiter);
        }
        if place.blank_below {
            after.push_str(self.ending);
        }
        let content = start + row.lead;
        self.table.push(start..content, before, true);
        // The line's `\r` stays: it belongs to the break.
        let line_end = start + row.chars - usize::from(row.ends_with_cr);
        let content_end = content + row.content.chars().count();
        self.table.push(content_end..line_end, after, false);
    }

    /// The edit, if it changes something and the rows make a grid.
    fn finish(self) -> Option<MadeTable> {
        let rows = self.rows.iter().map(|row| GridRow::parse(row));
        GridTable::from_rows(self.table.lines.start, rows.collect::<Option<_>>()?, true)?;
        (!self.table.pieces.is_empty()).then_some(self.table)
    }
}

fn state_of(fences: &FenceIndex, line: usize) -> FenceState {
    let state = fences.states(line..line + 1).next();
    state.unwrap_or(FenceState::Unknown)
}

/// Whether a table at line `first` needs no blank line above it: one is
/// there, or another block that this line, text already, does not continue.
fn stands_apart(lines: &mut Lines<'_>, fences: &FenceIndex, first: usize) -> bool {
    let above = first - 1;
    let blank = |text: &str| text.trim_matches(BLANKS).is_empty();
    lines.row(above).is_some_and(blank)
        || (lines.kind(above) == Kind::Boundary
            && matches!(lines.kind(first), Kind::Pipe | Kind::LonePipe | Kind::Text)
            && state_of(fences, first) == FenceState::Outside)
}

/// Whether the line can become a line of top-level text: it is one, or a
/// blank line above ends the list item or quote it is in, which it does not
/// where the line is indented.
fn may_leave(fences: &FenceIndex, row: &Source) -> bool {
    match state_of(fences, row.line) {
        FenceState::Outside => true,
        FenceState::Contained { .. } => row.is_blank() || row.indent == 0,
        FenceState::Inside { .. } | FenceState::Unknown => false,
    }
}
