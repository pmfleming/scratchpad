//! Long runs of lines known to hold no grid table.
//!
//! Whether a line is in a grid table can depend on lines as far away as a
//! table may reach. Where a long run of pipe lines is no grid (one row in
//! thousands has a cell too many, or it is longer than any table may be),
//! reading that far again for every key typed in it would cost more the
//! longer it is. So the locator remembers what made it none, and an edit
//! that leaves that as it is only has its own lines looked at.
use super::super::table::{delimiter_cells, row_cells};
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
    /// They are rows of one table, whose header is the first of them, and
    /// the row at this line is not strict or has another number of cells.
    Row(usize),
    /// They are rows of one table with more rows or cells than a grid may
    /// have.
    Size,
    /// Neither they nor the lines above them, as far as a table may reach,
    /// end a paragraph.
    NoBoundary,
    /// They are one paragraph without a delimiter row.
    NoDelimiter,
    /// They are one paragraph that the delimiter row at this line, which does
    /// not fit the line above it, keeps from holding a table (see `find`).
    Misfit(usize),
}

/// What a changed line of a run is to it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Changed {
    kind: Kind,
    is_delimiter: bool,
}

impl Changed {
    pub(super) fn of(lines: &mut Lines<'_>, line: usize) -> Self {
        let kind = lines.kind(line);
        Self {
            kind,
            is_delimiter: matches!(kind, Kind::Pipe | Kind::Text)
                && lines.row(line).and_then(delimiter_cells).is_some(),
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
    fn absorb(&mut self, edited: &Range<usize>, delta: isize) -> bool {
        let body = match self.reason {
            Reason::Row(_) | Reason::Size => self.lines.start + 2,
            Reason::NoBoundary | Reason::NoDelimiter => self.lines.start,
            Reason::Misfit(line) => line + 1,
        };
        let new = edited.len().saturating_add_signed(delta);
        if edited.start < body || edited.end > self.lines.end || new > MAX_NEW_LINES {
            return false;
        }
        match &mut self.reason {
            Reason::Row(line) if edited.contains(line) => return false,
            Reason::Row(line) if *line >= edited.end => *line = line.saturating_add_signed(delta),
            Reason::Size | Reason::NoBoundary if delta < 0 => return false,
            Reason::Row(_)
            | Reason::Size
            | Reason::NoBoundary
            | Reason::NoDelimiter
            | Reason::Misfit(_) => {}
        }
        self.lines.end = self.lines.end.saturating_add_signed(delta);
        true
    }

    /// Whether the line `changed` of the run leaves it one.
    fn admits(&self, changed: Changed) -> bool {
        match self.reason {
            Reason::Row(_) | Reason::Size => changed.kind.ends_table() == Some(false),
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
    /// runs they end. Returns the lines of those.
    pub(super) fn take_broken(
        &mut self,
        mut look: impl FnMut(usize) -> Changed,
    ) -> Vec<Range<usize>> {
        let mut broken = Vec::new();
        self.runs.retain_mut(|Remembered { run, changed }| {
            let kept = std::mem::take(changed)
                .into_iter()
                .all(|line| run.admits(look(line)));
            if !kept {
                broken.push(run.lines.clone());
            }
            kept
        });
        broken
    }
}

fn shift_run(run: &mut TablelessRun, delta: isize) {
    let Range { start, end } = run.lines;
    run.lines = start.saturating_add_signed(delta)..end.saturating_add_signed(delta);
    if let Reason::Row(line) | Reason::Misfit(line) = &mut run.reason {
        *line = line.saturating_add_signed(delta);
    }
}

/// The paragraph from line `first`, if it is a long one, reaches past `line`
/// and no table starts in it (none that matters starts more than `reach`
/// lines below `first`).
pub(super) fn long_paragraph(
    lines: &mut Lines<'_>,
    first: usize,
    line: usize,
    reach: usize,
) -> Option<TablelessRun> {
    if line - first < FEWEST_LINES {
        return None;
    }
    let until = first.saturating_add(reach).min(lines.count());
    let mut reason = Reason::NoDelimiter;
    let mut end = first;
    while end < until {
        let here = Changed::of(lines, end);
        if !here.continues_paragraph() {
            break;
        }
        if here.is_delimiter && end > first && reason == Reason::NoDelimiter {
            let header = lines.row(end - 1).map(row_cells);
            if lines.row(end).and_then(delimiter_cells) == header {
                return None;
            }
            reason = Reason::Misfit(end);
        }
        end += 1;
    }
    (end > line).then_some(TablelessRun {
        lines: first..end,
        reason,
    })
}

/// Why no boundary was found above a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unbounded {
    /// The line above this one is not decided.
    Undecided(usize),
    /// None from this line on, which is as far as a table may reach.
    TooManyLines(usize),
    /// Their text is more than a table may have.
    TooMuchText,
}

/// The run of lines around `line` that, like it, have no boundary above them
/// as near as a table may reach (`reach` lines), given what was found above
/// `line`.
pub(super) fn without_boundary(
    lines: &mut Lines<'_>,
    line: usize,
    above: Unbounded,
    reach: usize,
) -> TablelessRun {
    let start = match above {
        Unbounded::Undecided(first) => first,
        Unbounded::TooMuchText => line,
        Unbounded::TooManyLines(first) => {
            let clear = (first.saturating_sub(reach)..first)
                .rev()
                .take_while(|&above| !matches!(lines.kind(above), Kind::Boundary | Kind::Unknown))
                .last();
            (clear.unwrap_or(first) + reach + 1).min(line)
        }
    };
    let below = line + 1..line.saturating_add(reach).min(lines.count());
    let end = below
        .clone()
        .find(|&below| lines.kind(below) == Kind::Boundary)
        .unwrap_or(below.end.max(line + 1));
    TablelessRun {
        lines: start..end,
        reason: Reason::NoBoundary,
    }
}
