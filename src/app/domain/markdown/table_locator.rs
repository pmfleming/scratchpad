//! The table locator: which pipe tables of a document are shown as grids.
//!
//! One locator per document with Markdown on, kept with its fence index in
//! [`DocumentFences`](super::DocumentFences) and shared by every view of the
//! document. Display asks it which tables a laid-out slice holds; input asks
//! it whether a line is in one. What a table is follows GitHub Flavored
//! Markdown (see `find`); it is a grid only when all of
//! [`GridTable`]'s rules hold for the current text and every one of its lines
//! is known to be outside a fence. Anything else is plain source.
//!
//! Caching. Results, negative ones included, are kept for the current text:
//! the locator remembers which line ranges it has fully examined
//! ([`LineCoverage`]) and the grid tables it found there. Edits arrive in
//! order through [`TableLocator::apply_edit`], the fence index's edit log:
//!
//! - An edit that changes one line of a grid table, or a few of its body
//!   rows, marks those rows, one in the paragraph lines above a table (down
//!   from the line that ends whatever is above them) marks that paragraph,
//!   and one of the line after a table marks its end. The next lookup
//!   re-reads and re-checks what is marked only.
//! - An edit in a long run of lines known to hold no grid, which leaves what
//!   makes it so, has only its own lines looked at (see `tableless`).
//! - Any other edit that touches a table drops it, and forgets what was
//!   examined as far away as a new grid table could reach. Later lines move
//!   by the edit's line delta.
//!
//! Bounds. A lookup reads the slice it is given and, only for a pipe line
//! whose table may cross the slice edge, the lines around it (see `lines`),
//! as far as a table may reach ([`TABLE_REACH_LINES`]) and once: every line
//! it read that decides others is remembered as examined. Lines that the
//! disk has not delivered are not waited for: the lookup is then unfinished
//! ([`TableLocator::retries`]) and tried again.
//!
//! Work. A lookup, and an edit inside a row, visit only the cached tables
//! that meet their lines, and the memory charge is a running total kept as
//! tables come and go (see `cache`): neither grows with the number of tables
//! cached elsewhere in the document. An edit that moves lines moves the
//! tables after it.
mod cache;
mod coverage;
mod find;
mod grid;
mod lines;
mod read;
mod rows;
mod tableless;

#[cfg(test)]
pub(crate) use grid::MAX_TABLE_CELLS;
pub(crate) use grid::{
    GridRow, GridTable, MAX_ROW_BYTES, MAX_TABLE_BYTES, MAX_TABLE_COLUMNS, MAX_TABLE_ROWS,
    within_caps,
};
pub(crate) use rows::RowBlock;

pub(super) use find::paragraph_of;
pub(super) use lines::{AwaitedText, Kind, Lines};
pub(super) use read::line_text;

use super::{FenceEdit, FenceIndex, FenceState, LineClass};
use crate::app::capacity_metrics;
use crate::app::domain::buffer::PieceTreeLite;
use crate::app::memory_budget::{self, BudgetCategory};
use cache::CachedTables;
use coverage::LineCoverage;
use find::MAX_CONTEXT_LINES;
use std::ops::Range;
use std::sync::Arc;
use tableless::{Changed, TablelessRuns};

/// How many lines above or below a line can decide the tables it shows: a
/// table's rows and the paragraph above it.
pub(crate) const TABLE_REACH_LINES: usize = MAX_TABLE_ROWS + MAX_CONTEXT_LINES + 1;

/// The visible slice a lookup is about: whole lines of the document.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SliceLines<'a> {
    /// The lines, `\n`-separated, the last without its line break.
    pub(crate) text: &'a str,
    /// Document line of the first line of `text`.
    pub(crate) first_line: usize,
}

#[derive(Default)]
pub(crate) struct TableLocator {
    coverage: LineCoverage,
    tables: CachedTables,
    tableless: TablelessRuns,
    /// What the last lookup went on without, if it did.
    awaited: Option<AwaitedText>,
    retries: u64,
    charged_bytes: usize,
}

/// What a lookup reads from: the document, its fence states and the slice.
struct Lookup<'a> {
    tree: &'a PieceTreeLite,
    line_count: usize,
    slice: SliceText<'a>,
}

/// The slice's lines, split once.
struct SliceText<'a> {
    first_line: usize,
    lines: Vec<&'a str>,
}

impl SliceText<'_> {
    fn end_line(&self) -> usize {
        self.first_line + self.lines.len()
    }

    fn line(&self, line: usize) -> Option<&str> {
        self.lines.get(line.checked_sub(self.first_line)?).copied()
    }
}

impl TableLocator {
    #[must_use]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// The grid tables that have a line in `slice`, in document order. Reads
    /// beyond the slice only as the module documentation says; a failed read
    /// leaves that table plain source. A slice that runs past the document's
    /// last line cannot be the document's text (it was cut with a stale line
    /// count): it finds nothing and changes nothing.
    pub(crate) fn grid_tables(
        &mut self,
        tree: &PieceTreeLite,
        fences: &FenceIndex,
        slice: SliceLines<'_>,
    ) -> Vec<Arc<GridTable>> {
        capacity_metrics::record_markdown_table_locator_call();
        let lookup = Lookup {
            tree,
            line_count: tree.metrics().newlines + 1,
            slice: SliceText {
                first_line: slice.first_line,
                lines: slice.text.split('\n').collect(),
            },
        };
        if lookup.slice.end_line() > lookup.line_count {
            return Vec::new();
        }
        let lines = slice.first_line..lookup.slice.end_line();
        let mut awaited = self.awaited.take().unwrap_or_default();
        let _held = awaited.retry();
        self.refresh_marked(&lookup, &lines, &mut awaited);
        for gap in self.coverage.gaps(lines.clone()) {
            self.examine(&lookup, gap, &mut awaited);
        }
        self.charge();
        let grids = self
            .tables
            .intersecting(&lines)
            .iter()
            .filter(|cached| {
                cached.is_current() && cached.is_top_level(fences, &lookup, &mut awaited)
            })
            .map(|cached| Arc::clone(&cached.table))
            .collect();
        self.retries += u64::from(awaited.missing);
        self.awaited = awaited.missing.then_some(awaited);
        grids
    }

    /// The grid table holding document line `line`, if any: what input asks
    /// before it applies table rules. Reads the line (and its block, when it
    /// is not cached) as a one-line slice.
    pub(crate) fn table_at_line(
        &mut self,
        tree: &PieceTreeLite,
        fences: &FenceIndex,
        line: usize,
    ) -> Option<Arc<GridTable>> {
        if line > tree.metrics().newlines {
            return None; // past the document's last line
        }
        if self.tables.holding(line).is_none()
            && !self.tableless.has_changed()
            && self.coverage.gaps(line..line + 1).is_empty()
        {
            capacity_metrics::record_markdown_table_locator_call();
            return None; // examined, and in no grid table
        }
        let text = match self.cached_row_text(line) {
            Some(text) => text,
            None => read::line_text(tree, line, MAX_ROW_BYTES, None)?,
        };
        let slice = SliceLines {
            text: &text,
            first_line: line,
        };
        self.grid_tables(tree, fences, slice).into_iter().next()
    }

    /// Follows one edit of the document (see the module documentation).
    pub(crate) fn apply_edit(&mut self, edit: &FenceEdit) {
        match *edit {
            FenceEdit::Lines {
                first_line,
                removed_breaks,
                ref new_lines,
                ..
            } => self.apply_lines_edit(first_line, removed_breaks, new_lines),
            FenceEdit::Rescan { first_line } => {
                self.tables
                    .drop_meeting(&(first_line.saturating_sub(1)..usize::MAX));
                self.forget_examined(first_line.saturating_sub(TABLE_REACH_LINES)..usize::MAX);
            }
        }
        self.charge();
    }

    /// Forgets every result, as if no lookup had been made (first-display
    /// measurement).
    pub(crate) fn clear(&mut self) {
        self.tables.clear();
        self.coverage.clear();
        self.tableless.clear();
        self.awaited = None;
        self.charge();
    }

    /// How many lookups went on without text that was not in memory yet.
    /// What was laid out before the last of them is to be laid out again.
    #[must_use]
    pub(crate) fn retries(&self) -> u64 {
        self.retries
    }

    /// The grid tables it holds.
    #[must_use]
    pub(crate) fn cached_tables(&self) -> usize {
        self.tables.len()
    }

    /// Texts kept in memory for a lookup that is to be tried again.
    #[cfg(test)]
    pub(crate) fn held_bodies(&self) -> usize {
        self.awaited.as_ref().map_or(0, AwaitedText::held_bodies)
    }

    /// Bytes this locator charges to the memory budget.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn charged_bytes(&self) -> usize {
        self.charged_bytes
    }

    /// [`Self::charged_bytes`] counted from scratch, for tests of the
    /// running total it is kept from.
    #[cfg(test)]
    pub(crate) fn recounted_bytes(&self) -> usize {
        self.coverage.charged_bytes() + self.tables.recounted_bytes()
    }

    fn apply_lines_edit(&mut self, first: usize, removed_breaks: usize, new: &[LineClass]) {
        let edited = first..first + removed_breaks + 1;
        let delta = new.len() as isize - edited.len() as isize;
        let in_table = self.tables.note_edit(&edited, new, delta);
        let in_tableless = self.tableless.note_edit(&edited, delta);
        if in_table || in_tableless {
            if delta != 0 {
                self.coverage.resize(&edited, delta);
            }
            let ends_paragraph = |line| Kind::of_class(line) == Kind::Boundary;
            if delta != 0 || new.iter().any(ends_paragraph) {
                self.forget_below_table(first);
            }
            return;
        }
        let far = first.saturating_sub(TABLE_REACH_LINES)..edited.end + TABLE_REACH_LINES;
        self.coverage.remove(far.clone());
        self.coverage.shift_from(edited.end, delta);
        let end = far.end.saturating_add_signed(delta);
        self.tableless.forget(&(far.start..end));
    }

    /// Forgets what was examined right below the table that has line `line`:
    /// how far a table there is from the boundary above it has changed.
    fn forget_below_table(&mut self, line: usize) {
        if let Some(cached) = self.tables.holding(line) {
            let end = cached.table.lines().end;
            self.coverage.remove(end..end + MAX_CONTEXT_LINES + 2);
        }
    }

    /// Forgets what was examined in `lines`.
    fn forget_examined(&mut self, lines: Range<usize>) {
        self.tableless.forget(&lines);
        self.coverage.remove(lines);
    }

    /// Re-checks what edits marked in the tables `lines` meets. A table that
    /// is no longer a grid is dropped with what was examined around it.
    fn refresh_marked(
        &mut self,
        lookup: &Lookup<'_>,
        lines: &Range<usize>,
        awaited: &mut AwaitedText,
    ) {
        for lines in self.tables.refresh_marked(lines, lookup, awaited) {
            self.forget_around(lines);
        }
        if self.tableless.has_changed() {
            let look = |line| {
                let changed = lookup.at(line, awaited, |lines| Changed::with_cells(lines, line));
                (!awaited.missing).then_some(changed)
            };
            for lines in self.tableless.take_broken(look) {
                self.forget_around(lines);
            }
        }
    }

    /// Finds the grid tables that meet `gap` (lines of the slice not examined
    /// yet) and marks `gap`, and what else that examined, as examined; up to
    /// a line that depends on text that is awaited.
    fn examine(&mut self, lookup: &Lookup<'_>, gap: Range<usize>, awaited: &mut AwaitedText) {
        if !self.has_room(lookup) {
            return; // nothing cached: these lines stay plain
        }
        let mut line = gap.start;
        while line < gap.end {
            line = if let Some(cached) = self.tables.holding(line) {
                cached.table.lines().end
            } else if lookup.slice.line(line).is_some_and(may_be_row) {
                let region = find::region(&mut Lines::awaiting(lookup, awaited), line, gap.end);
                if awaited.missing {
                    self.coverage.insert(gap.start..line);
                    return;
                }
                self.remember(region)
            } else {
                line + 1
            };
        }
        self.coverage.insert(gap);
    }

    /// Whether the memory budget lets more be cached, if need be once all
    /// but the slice's tables is forgotten.
    fn has_room(&mut self, lookup: &Lookup<'_>) -> bool {
        if !memory_budget::over_budget(BudgetCategory::MarkdownTables) {
            return true;
        }
        self.keep_only(&(lookup.slice.first_line..lookup.slice.end_line()));
        !memory_budget::over_budget(BudgetCategory::MarkdownTables)
    }

    /// Caches what `region` found. Returns the line after it.
    fn remember(&mut self, region: find::Region) -> usize {
        let end = region.examined.end;
        self.coverage.insert(region.examined);
        for found in region.grids {
            self.tables.insert(found);
        }
        for run in region.tableless {
            self.tableless.remember(run);
        }
        end
    }

    /// Drops the table on `lines` and forgets what was examined as far away
    /// as another grid table could reach.
    fn forget_around(&mut self, lines: Range<usize>) {
        self.tables.drop_meeting(&lines);
        self.forget_examined(
            lines.start.saturating_sub(TABLE_REACH_LINES)
                ..lines.end.saturating_add(TABLE_REACH_LINES),
        );
    }

    /// Under memory pressure: forgets everything but the tables of `lines`.
    fn keep_only(&mut self, lines: &Range<usize>) {
        self.tables.keep_only(lines);
        self.coverage.clear();
        self.tableless.clear();
        for cached in self.tables.intersecting(lines) {
            self.coverage.insert(cached.table.lines());
        }
        self.charge();
    }

    /// The text of a cached, current row at `line`, so input need not read it.
    fn cached_row_text(&self, line: usize) -> Option<String> {
        let cached = self
            .tables
            .holding(line)
            .filter(|cached| cached.is_current())?;
        let row = cached.table.row_at_line(line)?;
        let ending = if row.crlf() { "\r" } else { "" };
        Some(format!("{}{ending}", row.text()))
    }

    /// Brings the budget's record up to the running totals: O(1).
    fn charge(&mut self) {
        let bytes = self.coverage.charged_bytes() + self.tables.charged_bytes();
        if bytes > self.charged_bytes {
            memory_budget::record_alloc(BudgetCategory::MarkdownTables, bytes - self.charged_bytes);
        } else {
            memory_budget::record_free(BudgetCategory::MarkdownTables, self.charged_bytes - bytes);
        }
        self.charged_bytes = bytes;
    }
}

impl Drop for TableLocator {
    fn drop(&mut self) {
        memory_budget::record_free(BudgetCategory::MarkdownTables, self.charged_bytes);
    }
}

/// Runs `look` on the document's lines around line `line`, read as far as it
/// asks for them. With `awaited`, text that is not in memory is not waited
/// for: `awaited` then says that some was missing.
pub(super) fn look_around<R>(
    tree: &PieceTreeLite,
    line: usize,
    awaited: Option<&mut AwaitedText>,
    look: impl FnOnce(&mut Lines<'_>) -> R,
) -> R {
    let lookup = Lookup {
        tree,
        line_count: tree.metrics().newlines + 1,
        slice: SliceText {
            first_line: line,
            lines: Vec::new(),
        },
    };
    match awaited {
        Some(awaited) => look(&mut Lines::awaiting(&lookup, awaited)),
        None => look(&mut Lines::new(&lookup)),
    }
}

/// A line of a grid table starts with a pipe.
fn may_be_row(line: &str) -> bool {
    line.starts_with('|')
}

#[cfg(test)]
thread_local! {
    static TABLE_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts one look at a cached table, for tests of how many a lookup or
/// an edit visits; nothing outside tests.
fn visit() {
    #[cfg(test)]
    TABLE_VISITS.with(|visits| visits.set(visits.get() + 1));
}

/// Cached tables visited on this thread since the last call.
#[cfg(test)]
pub(crate) fn take_table_visits() -> usize {
    TABLE_VISITS.with(|visits| visits.replace(0))
}
