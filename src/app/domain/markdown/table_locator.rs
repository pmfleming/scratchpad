//! The table locator: which pipe tables of a document are shown as grids.
//!
//! One locator per document with Markdown on, kept with its fence index in
//! [`DocumentFences`](super::DocumentFences) and shared by every view of the
//! document. Display asks it which tables a laid-out slice holds; input asks
//! it whether a line is in one. A table is a grid only when all of
//! [`GridTable`]'s rules hold for the current text and every one of its
//! lines is known to be outside a fence; anything else is plain source.
//!
//! Caching. Results, negative ones included, are kept for the current text:
//! the locator remembers which line ranges it has fully examined
//! ([`LineCoverage`]) and the grid tables it found there. Edits arrive in
//! order through [`TableLocator::apply_edit`], the fence index's edit log:
//!
//! - An edit that changes one line of a grid table and no line count marks
//!   that row; the next lookup re-reads and re-checks that row only.
//! - Any other edit drops the tables whose block it touches (a table depends
//!   on its lines and the blank lines around them) and forgets what it
//!   examined within [`MAX_TABLE_ROWS`] lines of the edit, the farthest a new
//!   grid table could reach. Later lines move by the edit's line delta.
//!
//! Bounds. A lookup reads the slice it is given and, only for a block that
//! crosses the slice edge and is a grid table so far, the rest of that block
//! (see `read`), never more than a grid table's caps.
mod coverage;
mod grid;
mod read;

pub use grid::{
    GridRow, GridTable, MAX_TABLE_BYTES, MAX_TABLE_CELLS, MAX_TABLE_COLUMNS, MAX_TABLE_ROWS,
};

use super::{FenceEdit, FenceIndex, FenceState};
use crate::app::capacity_metrics;
use crate::app::domain::buffer::PieceTreeLite;
use crate::app::memory_budget::{self, BudgetCategory};
use coverage::LineCoverage;
use grid::is_blank;
use read::Budget;
use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

/// The visible slice a lookup is about: whole lines of the document.
#[derive(Clone, Copy, Debug)]
pub struct SliceLines<'a> {
    /// The lines, `\n`-separated, the last without its line break.
    pub text: &'a str,
    /// Document line of the first line of `text`.
    pub first_line: usize,
}

/// A grid table with one row marked for re-reading after an edit.
#[derive(Clone, Debug)]
struct CachedTable {
    table: Arc<GridTable>,
    /// Document lines changed by single-line edits since the row was read.
    dirty: Vec<usize>,
}

#[derive(Default)]
pub struct TableLocator {
    coverage: LineCoverage,
    /// Sorted by first line; never overlapping.
    tables: Vec<CachedTable>,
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
    pub fn new() -> Self {
        Self::default()
    }

    /// The grid tables that have a line in `slice`, in document order. Reads
    /// beyond the slice only as the module documentation says; a failed read
    /// leaves that table plain source. A slice that runs past the document's
    /// last line cannot be the document's text (it was cut with a stale line
    /// count): it finds nothing and changes nothing.
    pub fn grid_tables(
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
        self.refresh_dirty_rows(&lookup, &lines);
        for gap in self.coverage.gaps(lines.clone()) {
            self.examine(&lookup, gap);
        }
        self.charge();
        self.intersecting(&lines)
            .filter(|cached| outside_fences(fences, &cached.table))
            .map(|cached| Arc::clone(&cached.table))
            .collect()
    }

    /// The grid table holding document line `line`, if any: what input asks
    /// before it applies table rules. Reads the line (and its block, when it
    /// is not cached) as a one-line slice.
    pub fn table_at_line(
        &mut self,
        tree: &PieceTreeLite,
        fences: &FenceIndex,
        line: usize,
    ) -> Option<Arc<GridTable>> {
        if line > tree.metrics().newlines {
            return None; // past the document's last line
        }
        if self.table_holding(line).is_none() && self.coverage.gaps(line..line + 1).is_empty() {
            capacity_metrics::record_markdown_table_locator_call();
            return None; // examined, and in no grid table
        }
        let text = match self.cached_row_text(line) {
            Some(text) => text,
            None => read::line_text(tree, line, MAX_TABLE_BYTES)?,
        };
        let slice = SliceLines {
            text: &text,
            first_line: line,
        };
        self.grid_tables(tree, fences, slice).into_iter().next()
    }

    /// Follows one edit of the document (see the module documentation).
    pub fn apply_edit(&mut self, edit: &FenceEdit) {
        match *edit {
            FenceEdit::Lines {
                first_line,
                removed_breaks,
                ref new_lines,
            } => self.apply_lines_edit(first_line, removed_breaks, new_lines.len()),
            FenceEdit::Rescan { first_line } => {
                self.drop_tables_touching(first_line.saturating_sub(1)..usize::MAX);
                self.coverage
                    .remove(first_line.saturating_sub(MAX_TABLE_ROWS)..usize::MAX);
            }
        }
        self.charge();
    }

    /// Forgets every result, as if no lookup had been made (first-display
    /// measurement).
    pub fn clear(&mut self) {
        self.tables.clear();
        self.coverage.clear();
        self.charge();
    }

    /// Bytes this locator charges to the memory budget.
    #[must_use]
    pub fn charged_bytes(&self) -> usize {
        self.charged_bytes
    }

    fn apply_lines_edit(&mut self, first: usize, removed_breaks: usize, new_lines: usize) {
        if removed_breaks == 0
            && new_lines == 1
            && let Some(cached) = self.table_holding_mut(first)
        {
            if !cached.dirty.contains(&first) {
                cached.dirty.push(first);
            }
            return;
        }
        let old_end = first + removed_breaks;
        let delta = new_lines as isize - 1 - removed_breaks as isize;
        self.drop_tables_touching(first.saturating_sub(1)..old_end + 2);
        self.coverage
            .remove(first.saturating_sub(MAX_TABLE_ROWS)..old_end + 1 + MAX_TABLE_ROWS);
        self.coverage.shift_from(old_end + 1, delta);
        for cached in &mut self.tables {
            if cached.table.first_line() > old_end {
                Arc::make_mut(&mut cached.table).shift(delta);
                for line in &mut cached.dirty {
                    *line = line.saturating_add_signed(delta);
                }
            }
        }
    }

    /// Re-reads the rows single-line edits changed in the tables `lines`
    /// meets. A row that no longer keeps its table a grid drops the table
    /// and what was examined around it.
    fn refresh_dirty_rows(&mut self, lookup: &Lookup<'_>, lines: &Range<usize>) {
        let mut broken = Vec::new();
        for cached in self
            .tables
            .iter_mut()
            .filter(|cached| intersects(&cached.table.lines(), lines))
        {
            for line in std::mem::take(&mut cached.dirty) {
                let text = dirty_row_text(lookup, line);
                let table = Arc::make_mut(&mut cached.table);
                if !text.is_some_and(|text| table.replace_row(line, &text)) {
                    broken.push(table.lines());
                    break;
                }
            }
        }
        for lines in broken {
            self.forget_around(lines);
        }
    }

    /// Finds the grid tables of the blocks that meet `gap` (lines of the
    /// slice not examined yet) and marks `gap` examined.
    fn examine(&mut self, lookup: &Lookup<'_>, gap: Range<usize>) {
        if memory_budget::over_budget(BudgetCategory::MarkdownTables) {
            self.keep_only(&(lookup.slice.first_line..lookup.slice.end_line()));
            if memory_budget::over_budget(BudgetCategory::MarkdownTables) {
                return; // nothing cached: these lines stay plain
            }
        }
        let mut line = gap.start;
        while line < gap.end {
            if let Some(end) = self
                .table_holding(line)
                .map(|cached| cached.table.lines().end)
            {
                line = end;
                continue;
            }
            if lookup.slice.line(line).is_none_or(is_blank) {
                line += 1;
                continue;
            }
            let block = block_in_slice(&lookup.slice, line);
            if let Some(table) = locate_block(lookup, block.clone()) {
                let lines = table.lines();
                self.coverage.insert(lines.clone());
                self.insert(table);
                line = line.max(lines.end);
            }
            line = line.max(block.end);
        }
        self.coverage.insert(gap);
    }

    fn insert(&mut self, table: GridTable) {
        let lines = table.lines();
        self.tables
            .retain(|cached| !intersects(&cached.table.lines(), &lines));
        let at = self
            .tables
            .partition_point(|cached| cached.table.first_line() < lines.start);
        self.tables.insert(
            at,
            CachedTable {
                table: Arc::new(table),
                dirty: Vec::new(),
            },
        );
    }

    /// Drops the tables whose lines meet `lines`.
    fn drop_tables_touching(&mut self, lines: Range<usize>) {
        self.tables
            .retain(|cached| !intersects(&cached.table.lines(), &lines));
    }

    /// Drops the table on `lines` and forgets what was examined as far away
    /// as another grid table could reach.
    fn forget_around(&mut self, lines: Range<usize>) {
        self.drop_tables_touching(lines.clone());
        self.coverage.remove(
            lines.start.saturating_sub(MAX_TABLE_ROWS)..lines.end.saturating_add(MAX_TABLE_ROWS),
        );
    }

    /// Under memory pressure: forgets everything but the tables of `lines`.
    fn keep_only(&mut self, lines: &Range<usize>) {
        self.tables
            .retain(|cached| intersects(&cached.table.lines(), lines));
        self.coverage.clear();
        for cached in &self.tables {
            self.coverage.insert(cached.table.lines());
        }
        self.charge();
    }

    fn table_holding(&self, line: usize) -> Option<&CachedTable> {
        let index = self
            .tables
            .partition_point(|cached| cached.table.first_line() <= line);
        let cached = self.tables.get(index.checked_sub(1)?)?;
        cached.table.lines().contains(&line).then_some(cached)
    }

    fn table_holding_mut(&mut self, line: usize) -> Option<&mut CachedTable> {
        let index = self
            .tables
            .partition_point(|cached| cached.table.first_line() <= line);
        let cached = self.tables.get_mut(index.checked_sub(1)?)?;
        cached.table.lines().contains(&line).then_some(cached)
    }

    /// The text of a cached, current row at `line`, so input need not read it.
    fn cached_row_text(&self, line: usize) -> Option<String> {
        let cached = self
            .table_holding(line)
            .filter(|cached| cached.dirty.is_empty())?;
        let row = cached.table.row_at_line(line)?;
        let ending = if row.crlf() { "\r" } else { "" };
        Some(format!("{}{ending}", row.text()))
    }

    fn intersecting<'a>(
        &'a self,
        lines: &'a Range<usize>,
    ) -> impl Iterator<Item = &'a CachedTable> + 'a {
        let first = self
            .tables
            .partition_point(|cached| cached.table.lines().end <= lines.start);
        self.tables
            .iter()
            .skip(first)
            .take_while(|cached| cached.table.first_line() < lines.end)
    }

    fn charge(&mut self) {
        let bytes = self.coverage.charged_bytes()
            + self.tables.capacity() * std::mem::size_of::<CachedTable>()
            + self
                .tables
                .iter()
                .map(|cached| cached.table.charged_bytes())
                .sum::<usize>();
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

/// The block (maximal run of non-blank lines) of the slice holding the
/// non-blank slice line `line`, clipped to the slice.
fn block_in_slice(slice: &SliceText<'_>, line: usize) -> Range<usize> {
    let mut start = line;
    while start > slice.first_line && slice.line(start - 1).is_some_and(|text| !is_blank(text)) {
        start -= 1;
    }
    let mut end = line + 1;
    while slice.line(end).is_some_and(|text| !is_blank(text)) {
        end += 1;
    }
    start..end
}

/// The grid table of the block whose slice part is `block`, if it is one.
/// The block continues beyond the slice when it reaches a slice edge that
/// is not a document edge; those lines are read only when the slice part is
/// all strict rows within the caps.
fn locate_block(lookup: &Lookup<'_>, block: Range<usize>) -> Option<GridTable> {
    let slice = &lookup.slice;
    let inside: Vec<&str> = block.clone().filter_map(|line| slice.line(line)).collect();
    // The document's last line has no line feed after it.
    let ends_document = block.end == lookup.line_count;
    let mut budget = Budget {
        rows: MAX_TABLE_ROWS.checked_sub(inside.len())?,
        bytes: MAX_TABLE_BYTES.checked_sub(
            inside
                .iter()
                .map(|line| line.len() + 1)
                .sum::<usize>()
                .saturating_sub(usize::from(ends_document)),
        )?,
    };
    if inside.iter().any(|line| GridRow::parse(line).is_none()) {
        return None;
    }
    let above = if block.start == slice.first_line && block.start > 0 {
        read::block_above(lookup.tree, block.start, budget)?
    } else {
        Vec::new()
    };
    budget.rows -= above.len();
    budget.bytes = budget
        .bytes
        .checked_sub(above.iter().map(|line| line.len() + 1).sum())?;
    let below = if block.end == slice.end_line() && block.end < lookup.line_count {
        read::block_below(lookup.tree, block.end, lookup.line_count, budget)?
    } else {
        Vec::new()
    };
    let lines: Vec<&str> = above
        .iter()
        .map(String::as_str)
        .chain(inside)
        .chain(below.iter().map(String::as_str))
        .collect();
    let first_line = block.start - above.len();
    let terminated = first_line + lines.len() < lookup.line_count;
    GridTable::from_lines(first_line, &lines, terminated)
}

/// The text of a dirty row at `line`: from the slice, or read beyond it.
/// `None` for a line longer than a whole table may be, which is rejected
/// before it is read, copied or parsed.
fn dirty_row_text<'s>(lookup: &'s Lookup<'_>, line: usize) -> Option<Cow<'s, str>> {
    match lookup.slice.line(line) {
        Some(text) => (text.len() <= MAX_TABLE_BYTES).then_some(Cow::Borrowed(text)),
        None => read::line_text(lookup.tree, line, MAX_TABLE_BYTES).map(Cow::Owned),
    }
}

fn outside_fences(fences: &FenceIndex, table: &GridTable) -> bool {
    fences
        .states(table.lines())
        .all(|state| state == FenceState::Outside)
}

fn intersects(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}
