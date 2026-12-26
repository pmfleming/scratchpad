//! Long runs of lines known to hold no grid table.
//!
//! Whether a line is in a grid table can depend on lines as far away as a
//! table may reach. Where a long run of pipe lines is no grid (one row in
//! thousands has a cell too many, or it is longer than any table may be),
//! reading that far again for every key typed in it would cost more the
//! longer it is. So the locator remembers what made it none, and an edit
//! that leaves that as it is only has its own lines looked at.
use super::super::table::{delimiter_cells, row_cells};
use super::find::{MAX_BYTES_ABOVE, MAX_LINES_ABOVE};
use super::grid::{GridRow, MAX_ROW_BYTES};
use super::lines::{Kind, Lines};
use std::ops::Range;

/// Shorter runs are read again after an edit.
const FEWEST_LINES: usize = 200;
/// Runs remembered at a time; the oldest goes first.
const MOST_RUNS: usize = 8;
/// Most lines an edit may put into a run and leave it one.
const MAX_NEW_LINES: usize = 64;

/// Why the lines of a run are in no grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reason {
    /// They are rows of one table, whose header is the first of them and has
    /// `columns` cells, and the row at `line` is not strict or has another
    /// number of cells.
    Row { line: usize, columns: usize },
    /// They are rows of one table with more rows or cells than a grid may
    /// have.
    Size,
    /// They are rows of one table with more text than a grid may have: at
    /// least `over` bytes more, the line `last`, edited last, not counted.
    Bytes { over: usize, last: usize },
    /// Neither they nor the lines above them, as far as a table may reach,
    /// end a paragraph.
    NoBoundary,
    /// They are one paragraph without a delimiter row.
    NoDelimiter,
    /// They are one paragraph that the delimiter row at this line, which does
    /// not fit the line above it, keeps from holding a table (see `find`).
    Misfit(usize),
}

impl Reason {
    /// Follows an edit of the lines `edited`, in the part of the run that may
    /// change. False if it may have ended what the reason says.
    fn outlasts(&mut self, edited: &Range<usize>, delta: isize) -> bool {
        match self {
            // The line itself is looked at (see `TablelessRun::admits`).
            Self::Row { line, .. } if edited.contains(line) => edited.len() == 1 && delta == 0,
            Self::Row { line, .. } => {
                if *line >= edited.end {
                    *line = line.saturating_add_signed(delta);
                }
                true
            }
            Self::Size | Self::NoBoundary => delta >= 0,
            Self::Bytes { over, last } => {
                let gone = if *edited == (*last..*last + 1) {
                    0
                } else {
                    edited.len() * MAX_ROW_BYTES
                };
                *last = edited.start;
                over.checked_sub(gone).map(|left| *over = left).is_some()
            }
            Self::NoDelimiter | Self::Misfit(_) => true,
        }
    }
}

/// What a changed line of a run is to it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Changed {
    kind: Kind,
    is_delimiter: bool,
    /// The cells of a strict row.
    cells: Option<usize>,
}

impl Changed {
    /// All but the cells.
    fn of(lines: &mut Lines<'_>, line: usize) -> Self {
        let kind = lines.kind(line);
        Self {
            kind,
            is_delimiter: matches!(kind, Kind::Pipe | Kind::Text)
                && lines.row(line).and_then(delimiter_cells).is_some(),
            cells: None,
        }
    }

    pub(super) fn with_cells(lines: &mut Lines<'_>, line: usize) -> Self {
        let row = lines.row(line).and_then(GridRow::parse);
        Self {
            cells: row.map(|row| row.cells().len()),
            ..Self::of(lines, line)
        }
    }

    fn continues_paragraph(self) -> bool {
        matches!(
            self.kind,
            Kind::Pipe | Kind::LonePipe | Kind::Text | Kind::Weak
        )
    }
}

#[derive(Clone, Debug)]
pub(super) struct TablelessRun {
    pub(super) lines: Range<usize>,
    pub(super) reason: Reason,
}

impl TablelessRun {
    /// Follows an edit that replaced the lines `edited` with as many and
    /// `delta` more, if the run may stay one: not if it reached the lines the
    /// reason is about, and not if it made lines fewer that the reason needs.
    /// Nor does a run stay one that got short: a table right below it may now
    /// be near enough to the lines above it.
    fn absorb(&mut self, edited: &Range<usize>, delta: isize) -> bool {
        let body = match self.reason {
            Reason::Row { .. } | Reason::Size | Reason::Bytes { .. } => self.lines.start + 2,
            Reason::NoBoundary | Reason::NoDelimiter => self.lines.start,
            Reason::Misfit(line) => line + 1,
        };
        let new = edited.len().saturating_add_signed(delta);
        if edited.start < body || edited.end > self.lines.end || new > MAX_NEW_LINES {
            return false;
        }
        let long = self.lines.len().saturating_add_signed(delta) >= FEWEST_LINES;
        if !(long && self.reason.outlasts(edited, delta)) {
            return false;
        }
        self.lines.end = self.lines.end.saturating_add_signed(delta);
        true
    }

    /// Whether the run's line `line`, now `changed`, leaves it one.
    fn admits(&self, line: usize, changed: Changed) -> bool {
        match self.reason {
            Reason::Row {
                line: flawed,
                columns,
            } => {
                changed.kind.ends_table() == Some(false)
                    && (line != flawed || changed.cells != Some(columns))
            }
            Reason::Size | Reason::Bytes { .. } => changed.kind.ends_table() == Some(false),
            Reason::NoBoundary => changed.kind != Kind::Boundary,
            Reason::NoDelimiter => changed.continues_paragraph() && !changed.is_delimiter,
            Reason::Misfit(_) => changed.continues_paragraph(),
        }
    }
}

/// A run with the lines that edits changed since they were last looked at.
#[derive(Debug)]
struct Remembered {
    run: TablelessRun,
    changed: Vec<usize>,
}

#[derive(Debug, Default)]
pub(super) struct TablelessRuns {
    runs: Vec<Remembered>,
}

impl TablelessRuns {
    pub(super) fn remember(&mut self, run: TablelessRun) {
        if run.lines.len() < FEWEST_LINES {
            return;
        }
        self.forget(&run.lines);
        if self.runs.len() == MOST_RUNS {
            self.runs.remove(0);
        }
        self.runs.push(Remembered {
            run,
            changed: Vec::new(),
        });
    }

    /// Forgets the runs that have a line in `lines`.
    pub(super) fn forget(&mut self, lines: &Range<usize>) {
        self.runs.retain(|remembered| {
            let run = &remembered.run.lines;
            run.end <= lines.start || run.start >= lines.end
        });
    }

    pub(super) fn clear(&mut self) {
        self.runs.clear();
    }

    /// Follows an edit that replaced the lines `edited` with as many and
    /// `delta` more. True if a run holds them all and stays one unless its
    /// new lines say otherwise ([`Self::take_broken`]).
    pub(super) fn note_edit(&mut self, edited: &Range<usize>, delta: isize) -> bool {
        let mut absorbed = false;
        for Remembered { run, changed } in &mut self.runs {
            let after = run.lines.start >= edited.end;
            if after {
                shift_run(run, delta);
            } else if run.absorb(edited, delta) {
                absorbed = true;
                changed.retain(|line| !edited.contains(line));
            } else {
                continue;
            }
            for line in changed.iter_mut().filter(|line| **line >= edited.end) {
                *line = line.saturating_add_signed(delta);
            }
            if !after {
                changed.extend(edited.start..edited.end.saturating_add_signed(delta));
            }
        }
        absorbed
    }

    /// Whether [`Self::take_broken`] has lines to look at.
    pub(super) fn has_changed(&self) -> bool {
        self.runs.iter().any(|run| !run.changed.is_empty())
    }

    /// Looks at the lines that edits changed, with `look`, and forgets the
    /// runs they end. Returns the lines of those. Lines that `look` cannot
    /// see yet stay to be looked at.
    pub(super) fn take_broken(
        &mut self,
        mut look: impl FnMut(usize) -> Option<Changed>,
    ) -> Vec<Range<usize>> {
        let mut broken = Vec::new();
        self.runs.retain_mut(|Remembered { run, changed }| {
            while let Some(&line) = changed.last() {
                let Some(now) = look(line) else {
                    return true;
                };
                if !run.admits(line, now) {
                    broken.push(run.lines.clone());
                    return false;
                }
                changed.pop();
            }
            true
        });
        broken
    }
}

fn shift_run(run: &mut TablelessRun, delta: isize) {
    let Range { start, end } = run.lines;
    run.lines = start.saturating_add_signed(delta)..end.saturating_add_signed(delta);
    if let Reason::Row { line, .. } | Reason::Misfit(line) | Reason::Bytes { last: line, .. } =
        &mut run.reason
    {
        *line = line.saturating_add_signed(delta);
    }
}

/// The paragraph from line `first`, as far as a table may reach, if it is a
/// long one, reaches past `line` and no table starts in it (none that matters
/// starts that far below `first`).
pub(super) fn long_paragraph(
    lines: &mut Lines<'_>,
    first: usize,
    line: usize,
) -> Option<TablelessRun> {
    if line - first < FEWEST_LINES {
        return None;
    }
    let until = first.saturating_add(MAX_LINES_ABOVE).min(lines.count());
    let mut reason = Reason::NoDelimiter;
    let (mut end, mut bytes) = (first, 0);
    while end < until && (end <= line || bytes <= MAX_BYTES_ABOVE) {
        let here = Changed::of(lines, end);
        if !here.continues_paragraph() {
            break;
        }
        if here.is_delimiter && end > first && reason == Reason::NoDelimiter {
            reason = misfit(lines, end)?;
        }
        bytes += lines.bytes(end);
        end += 1;
    }
    (end > line).then_some(TablelessRun {
        lines: first..end,
        reason,
    })
}

/// That the delimiter row at `line` does not fit the row above it, if so.
fn misfit(lines: &mut Lines<'_>, line: usize) -> Option<Reason> {
    let header = lines.row(line - 1).map(row_cells);
    let fits = lines.row(line).and_then(delimiter_cells) == header;
    (!fits).then_some(Reason::Misfit(line))
}

/// Why no boundary was found above a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unbounded {
    /// The line above this one is not decided.
    Undecided(usize),
    /// None from this line on: a table reaches over no more lines, or over no
    /// more text.
    TooFar(usize),
}

/// The run of lines around `line` that, like it, have no boundary above them
/// as near as a table may reach, given what was found above `line`.
pub(super) fn without_boundary(
    lines: &mut Lines<'_>,
    line: usize,
    above: Unbounded,
) -> TablelessRun {
    let start = match above {
        Unbounded::Undecided(first) => first,
        Unbounded::TooFar(first) => first_too_far(lines, first).min(line),
    };
    let until = line.saturating_add(MAX_LINES_ABOVE).min(lines.count());
    let (mut end, mut bytes) = (line + 1, 0);
    while end < until && bytes <= MAX_BYTES_ABOVE && lines.kind(end) != Kind::Boundary {
        bytes += lines.bytes(end);
        end += 1;
    }
    TablelessRun {
        lines: start..end,
        reason: Reason::NoBoundary,
    }
}

/// The first line that has no boundary as near above it as a table may
/// reach, given that there is none from line `first` to one that is so.
/// Looks no further up than a table may reach from `first`.
fn first_too_far(lines: &mut Lines<'_>, first: usize) -> usize {
    let highest = first.saturating_sub(MAX_LINES_ABOVE);
    let (mut top, mut bytes) = (first, 0);
    while top > highest
        && bytes <= MAX_BYTES_ABOVE
        && !matches!(lines.kind(top - 1), Kind::Boundary | Kind::Unknown)
    {
        top -= 1;
        bytes += lines.bytes(top);
    }
    let (mut line, mut bytes) = (top, 0);
    while line <= top + MAX_LINES_ABOVE && bytes <= MAX_BYTES_ABOVE {
        bytes += lines.bytes(line);
        line += 1;
    }
    line
}
