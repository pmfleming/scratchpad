//! The grid tables a locator holds, sorted by line, with their memory
//! charge kept as a running total.
//!
//! Every change goes through this type, which adjusts the total by what the
//! change adds or removes, so the locator's charge never walks every table.
//! The tables are sorted and never overlap, so the ones meeting a line
//! range are a contiguous run found by binary search: a lookup or an edit
//! visits only those (and an edit that moves lines, the ones after it).
use super::find::{self, Found};
use super::grid::MAX_ROW_BYTES;
use super::lines::{AwaitedText, Lines};
use super::{FenceIndex, FenceState, GridTable, LineClass, Lookup, look_around, read};
use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

/// A grid table, with what edits since it was read left to check.
#[derive(Clone, Debug)]
pub(super) struct CachedTable {
    pub(super) table: Arc<GridTable>,
    /// See [`Found::paragraph`].
    paragraph: usize,
    /// Document lines changed by single-line edits since the row was read.
    dirty: Vec<usize>,
    /// A line from the boundary to the header changed.
    paragraph_dirty: bool,
    /// The line after the table changed.
    end_dirty: bool,
}

impl CachedTable {
    fn new(found: Found) -> Self {
        Self {
            table: Arc::new(found.table),
            paragraph: found.paragraph,
            dirty: Vec::new(),
            paragraph_dirty: false,
            end_dirty: false,
        }
    }

    /// Nothing is left to check.
    pub(super) fn is_current(&self) -> bool {
        self.dirty.is_empty() && !self.paragraph_dirty && !self.end_dirty
    }

    /// Marks row `line` as changed.
    fn mark_row(&mut self, line: usize) {
        if !self.dirty.contains(&line) {
            self.dirty.push(line);
        }
    }

    /// The boundary above the table's paragraph, line 0 if there is none.
    fn boundary(&self) -> usize {
        self.paragraph.saturating_sub(1)
    }

    /// Whether an edit of the lines `edited` makes the header, with text
    /// right above it, a delimiter row: that text then starts a table, or
    /// none can start below it.
    fn header_joins_paragraph(&self, edited: &Range<usize>, new: &[LineClass]) -> bool {
        let header = self.table.first_line();
        edited.start == header
            && self.paragraph < header
            && new.first().is_some_and(LineClass::delimiter_row)
    }

    /// Whether the table is top-level Markdown, all its lines known to be
    /// outside fenced code, HTML blocks and containers. Lines right above it
    /// that are not end what was open: it must start in a paragraph that
    /// starts below them.
    pub(super) fn is_top_level(
        &self,
        fences: &FenceIndex,
        lookup: &Lookup<'_>,
        awaited: &mut AwaitedText,
    ) -> bool {
        let lines = self.table.lines();
        let outside = |state| state == FenceState::Outside;
        if !fences.all_outside(lines.clone()) {
            return false;
        }
        let above = fences.states(self.paragraph..lines.start);
        let other = above
            .enumerate()
            .filter(|(_, state)| !outside(*state))
            .last();
        other.is_none_or(|(index, _)| {
            let first = self.paragraph + index + 1;
            lookup.at(lines.start, awaited, |around| {
                find::starts_from(around, first, lines.start)
            })
        })
    }

    /// Reads the marked rows again, and checks the marked lines around the
    /// table; `total` moves with its charge. False if they no longer make it
    /// a grid. What depends on text that is awaited stays marked.
    fn refresh(
        &mut self,
        lookup: &Lookup<'_>,
        awaited: &mut AwaitedText,
        total: &mut usize,
    ) -> bool {
        while let Some(&line) = self.dirty.last() {
            let text = lookup.row_text(line, awaited);
            if awaited.missing {
                return true;
            }
            let kept = edit_table(self, total, |table| {
                text.is_some_and(|text| table.replace_row(line, &text))
            });
            if !kept {
                return false;
            }
            self.dirty.pop();
        }
        self.check_edges(lookup, awaited)
    }

    /// The part of [`Self::refresh`] about the lines around the table. They
    /// are read from the slice if it reaches the table's edge.
    fn check_edges(&mut self, lookup: &Lookup<'_>, awaited: &mut AwaitedText) -> bool {
        let lines = self.table.lines();
        if self.paragraph_dirty {
            let paragraph = lookup.at(lines.start, awaited, |around| {
                find::paragraph_of(around, lines.start)
            });
            if awaited.missing {
                return true;
            }
            let Some(paragraph) = paragraph else {
                return false;
            };
            self.paragraph = paragraph;
            self.paragraph_dirty = false;
        }
        if !self.end_dirty {
            return true;
        }
        let ends = lookup.at(lines.end, awaited, |around| {
            find::ends_at(around, lines.end)
        });
        self.end_dirty = awaited.missing;
        ends || awaited.missing
    }
}

impl Lookup<'_> {
    /// Runs `check` on the document's lines around line `line`: with this
    /// lookup's slice if it reaches there, so that what it holds is not read
    /// again, else with none, so that nothing between is read.
    pub(super) fn at<R>(
        &self,
        line: usize,
        awaited: &mut AwaitedText,
        check: impl FnOnce(&mut Lines<'_>) -> R,
    ) -> R {
        if (self.slice.first_line..=self.slice.end_line()).contains(&line) {
            return check(&mut Lines::awaiting(self, awaited));
        }
        look_around(self.tree, line, Some(awaited), check)
    }

    /// The text of the changed row at `line`: from the slice, or read beyond
    /// it. `None` for a line longer than a row may be, which is rejected
    /// before it is read, copied or parsed.
    fn row_text(&self, line: usize, awaited: &mut AwaitedText) -> Option<Cow<'_, str>> {
        match self.slice.line(line) {
            Some(text) => (text.len() <= MAX_ROW_BYTES).then_some(Cow::Borrowed(text)),
            None => read::line_text(self.tree, line, MAX_ROW_BYTES, Some(awaited)).map(Cow::Owned),
        }
    }
}

#[derive(Default)]
pub(super) struct CachedTables {
    /// Sorted by first line; never overlapping.
    tables: Vec<CachedTable>,
    /// The charged bytes of every table in `tables`.
    table_bytes: usize,
}

impl CachedTables {
    pub(super) fn len(&self) -> usize {
        self.tables.len()
    }

    /// Bytes to charge: the vector and every table.
    pub(super) fn charged_bytes(&self) -> usize {
        self.tables.capacity() * std::mem::size_of::<CachedTable>() + self.table_bytes
    }

    /// Indexes of the tables that have a line in `lines`.
    pub(super) fn meeting(&self, lines: &Range<usize>) -> Range<usize> {
        let first = self
            .tables
            .partition_point(|cached| cached.table.lines().end <= lines.start);
        let end = self
            .tables
            .partition_point(|cached| cached.table.first_line() < lines.end);
        first..end.max(first)
    }

    /// The tables that have a line in `lines`, in order.
    pub(super) fn intersecting(&self, lines: &Range<usize>) -> &[CachedTable] {
        &self.tables[self.meeting(lines)]
    }

    pub(super) fn holding(&self, line: usize) -> Option<&CachedTable> {
        self.intersecting(&(line..line + 1)).first()
    }

    /// Adds a table, dropping any it overlaps.
    pub(super) fn insert(&mut self, found: Found) {
        let lines = found.table.lines();
        let at = self.meeting(&lines);
        self.remove(at.clone());
        let cached = CachedTable::new(found);
        self.table_bytes += table_bytes(&cached);
        self.tables.insert(at.start, cached);
    }

    /// Drops the tables that have a line in `lines`.
    pub(super) fn drop_meeting(&mut self, lines: &Range<usize>) {
        let at = self.meeting(lines);
        self.remove(at);
    }

    /// Keeps only the tables that have a line in `lines`.
    pub(super) fn keep_only(&mut self, lines: &Range<usize>) {
        let at = self.meeting(lines);
        self.tables.truncate(at.end);
        self.tables.drain(..at.start);
        self.table_bytes = self.tables.iter().map(table_bytes).sum();
    }

    pub(super) fn clear(&mut self) {
        self.tables.clear();
        self.table_bytes = 0;
    }

    /// Follows an edit that replaced the lines `edited` with those of the
    /// classes `new`, `delta` more. True if it changed one line, or a few
    /// body rows, of one table: then only that table's rows, and tables that
    /// depend on them as lines above them, are marked. Any other edit drops
    /// the tables it touches, and marks those it touches the lines around.
    pub(super) fn note_edit(
        &mut self,
        edited: &Range<usize>,
        new: &[LineClass],
        delta: isize,
    ) -> bool {
        let at = self.meeting(edited);
        let in_rows = at.len() == 1
            && !self.tables[at.start].header_joins_paragraph(edited, new)
            && self.change_rows(at.start, edited, delta);
        let after = if in_rows {
            at.end
        } else {
            self.remove(at.clone());
            at.start
        };
        self.mark_end_before(at.start, edited);
        self.mark_paragraphs(after, edited);
        if delta != 0 {
            self.shift_from(after, edited, delta);
        }
        in_rows
    }

    /// Follows an edit of the lines `edited` in the table at index `at`, if
    /// it is one that changes only rows of it: marks them to be read again.
    fn change_rows(&mut self, at: usize, edited: &Range<usize>, delta: isize) -> bool {
        let cached = &mut self.tables[at];
        if delta == 0 && edited.len() == 1 {
            cached.mark_row(edited.start);
            return true;
        }
        if !cached.table.can_splice(edited, delta) {
            return false;
        }
        edit_table(cached, &mut self.table_bytes, |table| {
            table.splice(edited, delta);
        });
        cached.dirty.retain(|line| !edited.contains(line));
        for line in &mut cached.dirty {
            if *line >= edited.end {
                *line = line.saturating_add_signed(delta);
            }
        }
        cached
            .dirty
            .extend(edited.start..edited.end.saturating_add_signed(delta));
        true
    }

    /// Marks the end of the table before index `at` if the line after it is
    /// one of `edited`.
    fn mark_end_before(&mut self, at: usize, edited: &Range<usize>) {
        if let Some(cached) = at
            .checked_sub(1)
            .and_then(|index| self.tables.get_mut(index))
            && edited.contains(&cached.table.lines().end)
        {
            cached.end_dirty = true;
        }
    }

    /// Marks the paragraphs above tables that hold one of the lines `edited`, among the
    /// tables from index `from` on, which start after them. A later table's
    /// paragraph starts no earlier.
    fn mark_paragraphs(&mut self, from: usize, edited: &Range<usize>) {
        for cached in &mut self.tables[from..] {
            super::visit();
            if cached.boundary() >= edited.end {
                break;
            }
            cached.paragraph_dirty = true;
            cached.paragraph = cached.paragraph.min(edited.start);
        }
    }

    /// Moves the tables from index `from` on by `delta` lines, after an edit
    /// of the lines `edited` above them.
    fn shift_from(&mut self, from: usize, edited: &Range<usize>, delta: isize) {
        for cached in &mut self.tables[from..] {
            super::visit();
            match Arc::get_mut(&mut cached.table) {
                Some(table) => table.shift(delta),
                // Shared with a layout: copied, which may change its charge.
                None => edit_table(cached, &mut self.table_bytes, |table| table.shift(delta)),
            }
            if cached.boundary() >= edited.end {
                cached.paragraph = cached.paragraph.saturating_add_signed(delta);
            }
            for line in &mut cached.dirty {
                *line = line.saturating_add_signed(delta);
            }
        }
    }

    /// Re-reads the rows edits changed in the tables that have a line in
    /// `lines`, and re-checks the lines around them that edits changed.
    /// Returns the lines of each table that is no longer a grid (left in
    /// place for the caller to forget, with what was examined around it).
    pub(super) fn refresh_marked(
        &mut self,
        lines: &Range<usize>,
        lookup: &Lookup<'_>,
        awaited: &mut AwaitedText,
    ) -> Vec<Range<usize>> {
        let at = self.meeting(lines);
        let Self {
            tables,
            table_bytes,
        } = self;
        let mut broken = Vec::new();
        for cached in &mut tables[at] {
            super::visit();
            if !cached.refresh(lookup, awaited, table_bytes) {
                broken.push(cached.table.lines());
            }
        }
        broken
    }

    fn remove(&mut self, at: Range<usize>) {
        for cached in self.tables.drain(at) {
            super::visit();
            self.table_bytes -= table_bytes(&cached);
        }
    }

    /// The charge counted from scratch, for tests of the running total.
    #[cfg(test)]
    pub(super) fn recounted_bytes(&self) -> usize {
        self.tables.capacity() * std::mem::size_of::<CachedTable>()
            + self.tables.iter().map(table_bytes).sum::<usize>()
    }
}

fn table_bytes(cached: &CachedTable) -> usize {
    cached.table.charged_bytes()
}

/// Changes the table of `cached` (copying it first if a layout shares it)
/// and moves `total` by the change in its charge. O(blocks of that table).
fn edit_table<R>(
    cached: &mut CachedTable,
    total: &mut usize,
    change: impl FnOnce(&mut GridTable) -> R,
) -> R {
    super::visit();
    let before = table_bytes(cached);
    let result = change(Arc::make_mut(&mut cached.table));
    *total = *total - before + table_bytes(cached);
    result
}
