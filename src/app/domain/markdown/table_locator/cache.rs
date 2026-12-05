//! The grid tables a locator holds, sorted by line, with their memory
//! charge kept as a running total.
//!
//! Every change goes through this type, which adjusts the total by what the
//! change adds or removes, so the locator's charge never walks every table.
//! The tables are sorted and never overlap, so the ones meeting a line
//! range are a contiguous run found by binary search: a lookup or an edit
//! visits only those (and an edit that moves lines, the ones after it).
use super::GridTable;
use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

/// A grid table with the rows single-line edits changed since it was read.
#[derive(Clone, Debug)]
pub(super) struct CachedTable {
    pub(super) table: Arc<GridTable>,
    /// Document lines changed by single-line edits since the row was read.
    pub(super) dirty: Vec<usize>,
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

    pub(super) fn holding_mut(&mut self, line: usize) -> Option<&mut CachedTable> {
        let at = self.meeting(&(line..line + 1));
        self.tables[at].first_mut()
    }

    /// Adds `table`, dropping any table it overlaps.
    pub(super) fn insert(&mut self, table: GridTable) {
        let lines = table.lines();
        let at = self.meeting(&lines);
        self.remove(at.clone());
        let cached = CachedTable {
            table: Arc::new(table),
            dirty: Vec::new(),
        };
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

    /// Moves the tables that start after line `after` by `delta` lines.
    pub(super) fn shift_after(&mut self, after: usize, delta: isize) {
        let from = self
            .tables
            .partition_point(|cached| cached.table.first_line() <= after);
        for cached in &mut self.tables[from..] {
            super::visit();
            match Arc::get_mut(&mut cached.table) {
                Some(table) => table.shift(delta),
                // Shared with a layout: copied, which may change its charge.
                None => edit_table(cached, &mut self.table_bytes, |table| table.shift(delta)),
            }
            for line in &mut cached.dirty {
                *line = line.saturating_add_signed(delta);
            }
        }
    }

    /// Re-reads, through `row_text`, the rows single-line edits changed in
    /// the tables that have a line in `lines`. Returns the lines of each
    /// table one of whose rows no longer keeps it a grid (left in place for
    /// the caller to forget, with what was examined around it).
    pub(super) fn refresh_dirty_rows<'t>(
        &mut self,
        lines: &Range<usize>,
        mut row_text: impl FnMut(usize) -> Option<Cow<'t, str>>,
    ) -> Vec<Range<usize>> {
        let at = self.meeting(lines);
        let Self {
            tables,
            table_bytes,
        } = self;
        let mut broken = Vec::new();
        for cached in &mut tables[at] {
            super::visit();
            for line in std::mem::take(&mut cached.dirty) {
                let text = row_text(line);
                let kept = edit_table(cached, table_bytes, |table| {
                    text.is_some_and(|text| table.replace_row(line, &text))
                });
                if !kept {
                    broken.push(cached.table.lines());
                    break;
                }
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
/// and moves `total` by the change in its charge. O(rows of that table).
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
