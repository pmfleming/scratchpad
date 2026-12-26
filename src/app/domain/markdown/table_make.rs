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
//!   lines that would not make a grid (over a cap) are refused, the latter
//!   without reading or building more than a grid may hold.
//!
//! "Make this plain text" is the opposite ([`plain_text`]): it puts a
//! backslash before the first pipe of the delimiter row, which leaves every
//! Markdown program a paragraph that reads the same. "Make this a table"
//! takes that backslash away again, from lines without a delimiter row, and
//! leaves text right above as it was.
use super::cell_edit::empty_row;
use super::table::{delimiter_cells, row_cells, table_delimiter};
use super::table_locator::{
    AwaitedText, GridRow, GridTable, Kind, Lines, MAX_TABLE_BYTES, MAX_TABLE_ROWS, look_around,
    paragraph_of, within_caps,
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
        let pointed = match candidate_lines(lines, pointed) {
            Candidates::NoPipe => return None,
            Candidates::TooMuch => return Some(MakeTable::Refused),
            Candidates::Lines(lines) => lines,
        };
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
        let _held = self.awaited.retry();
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

/// The lines that may become a table.
enum Candidates {
    /// None of those pointed at holds a pipe.
    NoPipe,
    /// They are more lines or text than a table may have.
    TooMuch,
    Lines(Range<usize>),
}

/// What a table still has room for.
struct Room {
    lines: usize,
    bytes: usize,
}

impl Room {
    /// For `lines` lines of a table.
    fn of(lines: usize) -> Self {
        let bytes = MAX_TABLE_BYTES;
        Self { lines, bytes }
    }

    /// Whether there is room for line `line`, which is then taken.
    fn take(&mut self, lines: &mut Lines<'_>, line: usize) -> bool {
        let left = (
            self.lines.checked_sub(1),
            self.bytes.checked_sub(lines.bytes(line)),
        );
        let (Some(lines), Some(bytes)) = left else {
            return false;
        };
        *self = Self { lines, bytes };
        true
    }
}

/// The lines `pointed` names.
fn candidate_lines(lines: &mut Lines<'_>, pointed: &PointedLines) -> Candidates {
    match pointed {
        PointedLines::Selected(selected) => selected_lines(lines, selected),
        PointedLines::Caret(line) => lines_around(lines, *line),
    }
}

/// `selected`, of which as much is looked at for a pipe as a table may have:
/// the first line alone of more lines than that, which are refused anyway.
fn selected_lines(lines: &mut Lines<'_>, selected: &Range<usize>) -> Candidates {
    if selected.len() > MAX_LINES {
        return if holds_pipe(lines, selected.start) {
            Candidates::TooMuch
        } else {
            Candidates::NoPipe
        };
    }
    let mut room = Room::of(MAX_LINES);
    for line in selected.clone() {
        if holds_pipe(lines, line) {
            return Candidates::Lines(selected.clone());
        }
        if !room.take(lines, line) {
            break;
        }
    }
    Candidates::NoPipe
}

/// The run of lines with a pipe around `line`.
fn lines_around(lines: &mut Lines<'_>, line: usize) -> Candidates {
    if !holds_pipe(lines, line) {
        return Candidates::NoPipe;
    }
    let goes_on = |lines: &mut Lines<'_>, line: usize| {
        holds_pipe(lines, line) && lines.kind(line) != Kind::Boundary
    };
    let mut room = Room::of(MAX_TABLE_ROWS);
    let (mut first, mut end) = (line, line + 1);
    while first > 0 && goes_on(lines, first - 1) {
        first -= 1;
        if !room.take(lines, first) {
            return Candidates::TooMuch;
        }
    }
    while goes_on(lines, end) {
        if !room.take(lines, end) {
            return Candidates::TooMuch;
        }
        end += 1;
    }
    Candidates::Lines(first..end)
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
    /// Chars before its content: the blanks, and the backslash taken away
    /// ([`Self::take_escape`]).
    lead: usize,
    content: String,
    line: usize,
}

impl Source {
    fn read(text: &str, line: usize) -> Self {
        let indented = text.trim_start_matches(BLANKS);
        let indent = text.len() - indented.len();
        Self {
            chars: text.chars().count(),
            ends_with_cr: text.ends_with('\r'),
            indent,
            lead: indent,
            content: indented.trim_end_matches(BLANKS).to_owned(),
            line,
        }
    }

    /// Makes it the delimiter row it was before [`plain_text`], if it was one.
    fn take_escape(&mut self) -> bool {
        let row = plain_delimiter(&self.content).map(str::to_owned);
        let taken = row.is_some();
        if let Some(row) = row {
            self.lead += ESCAPE.len();
            self.content = row;
        }
        taken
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
    /// It was made plain text before.
    restored: bool,
    ending: &'static str,
}

/// The delimiter row of `sources`, which lost its backslash if none is one as
/// written.
fn restored_delimiter(sources: &mut [Source]) -> Option<usize> {
    let mut plain = Vec::new();
    for (index, row) in sources.iter_mut().enumerate() {
        if row.take_escape() {
            plain.push(index);
        }
    }
    let first = *plain.first()?;
    // At the top it is the header if the next row was one, too.
    let mut rows = (0..sources.len()).filter(|&index| !sources[index].is_blank());
    let second = (rows.next() == Some(first)).then(|| rows.next()).flatten();
    Some(second.filter(|row| plain.contains(row)).unwrap_or(first))
}

/// Whether the line break of the only line `line` follows that of the line
/// above it, which ends with `\r\n`: it has none of its own.
fn follows_crlf(lines: &mut Lines<'_>, line: usize) -> bool {
    line > 0
        && line + 1 == lines.count()
        && lines
            .row(line - 1)
            .is_some_and(|above| above.ends_with('\r'))
}

impl Rows {
    fn read(lines: &mut Lines<'_>, pointed: Range<usize>) -> Option<Self> {
        let mut room = Room::of(MAX_LINES);
        let mut crlf = follows_crlf(lines, pointed.start);
        let mut sources = Vec::with_capacity(pointed.len());
        for line in pointed {
            if !room.take(lines, line) {
                return None;
            }
            let text = lines.row(line)?;
            crlf |= text.ends_with('\r');
            sources.push(Source::read(text, line));
        }
        while sources.last().is_some_and(Source::is_blank) {
            sources.pop();
        }
        let written = sources
            .iter()
            .position(|row| delimiter_cells(&row.content).is_some());
        let delimiter = written.or_else(|| restored_delimiter(&mut sources));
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
            restored: written.is_none() && delimiter.is_some(),
            ending: if crlf { "\r\n" } else { "\n" },
        })
    }

    /// Whether the table needs no blank line above its first line `first`:
    /// it stands apart, or is one again that needed none before.
    fn may_follow(&self, lines: &mut Lines<'_>, fences: &FenceIndex, first: usize) -> bool {
        first == 0
            || stands_apart(lines, fences, first)
            || (self.restored
                && delimiter_cells(&self.sources[0].content).is_none()
                && state_of(fences, first) == FenceState::Outside
                && paragraph_of(lines, first).is_some())
    }

    /// The columns the table gets, if it may have that many cells.
    fn columns(&self) -> Option<usize> {
        let rows = self.sources.iter().filter(|row| !row.is_blank());
        let added = usize::from(self.delimiter.is_none_or(|index| index == 0));
        let columns = rows
            .clone()
            .map(|row| row_cells(&row.content))
            .max()?
            .max(1);
        within_caps(rows.count() + added, columns, 0).then_some(columns)
    }

    /// The edit, if the lines are top-level text and the rows make a grid.
    fn into_table(self, lines: &mut Lines<'_>, fences: &FenceIndex) -> Option<MadeTable> {
        let first = self.sources.first()?.line;
        let end = first + self.sources.len();
        if !self.sources.iter().all(|row| may_leave(fences, row)) {
            return None;
        }
        let blank_above = !self.may_follow(lines, fences, first);
        let blank_below = end < lines.count() && lines.kind(end).ends_table() != Some(true);
        let mut made = Making {
            table: MadeTable {
                lines: first..end,
                pieces: Vec::new(),
            },
            rows: Vec::with_capacity(self.sources.len() + 1),
            columns: self.columns()?,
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
        let crlf = self.ending == "\r\n";
        if place.header_missing {
            let header = empty_row(self.columns);
            before.push_str(&header);
            before.push_str(self.ending);
            self.add_line(header, crlf);
        }
        before.push_str(opening);
        self.add_line(
            format!("{opening}{}{closing}", row.content),
            row.ends_with_cr,
        );
        let mut after = closing;
        if place.delimiter_missing {
            let delimiter = format!("|{}", " --- |".repeat(self.columns));
            after.push_str(self.ending);
            after.push_str(&delimiter);
            self.add_line(delimiter, crlf);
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

    /// Adds a line of the table, for [`Self::finish`].
    fn add_line(&mut self, mut row: String, crlf: bool) {
        if crlf {
            row.push('\r');
        }
        self.rows.push(row);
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
