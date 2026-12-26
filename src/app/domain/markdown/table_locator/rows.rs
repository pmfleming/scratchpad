//! The rows of a grid table, held in blocks.
//!
//! A table may have tens of thousands of rows, and one edit changes one of
//! them while a layout still holds the table as it was. So the rows are
//! held in shared blocks of about [`BLOCK_CELLS`] cells: copying a table
//! copies the list of blocks, and changing a row copies its block alone.
//! Every change gives the block a new id, so what display works out for a
//! block (the widths of its columns) is kept under that id for as long as
//! its rows stay as they are.
use super::grid::GridRow;
use std::ops::{Index, Range};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Cells a new block holds, in whole rows; edits may double it.
const BLOCK_CELLS: usize = 256;
/// Fewest and most rows of a new block.
const BLOCK_ROWS: std::ops::RangeInclusive<usize> = 4..=64;

/// A run of rows of a table.
#[derive(Clone, Debug)]
pub(crate) struct RowBlock {
    id: u64,
    rows: Vec<GridRow>,
    charged_bytes: usize,
    /// Bytes of its longest line.
    longest: usize,
}

impl RowBlock {
    fn new(rows: Vec<GridRow>) -> Self {
        let mut block = Self {
            id: 0,
            rows,
            charged_bytes: 0,
            longest: 0,
        };
        block.changed();
        block
    }

    /// Names these rows: no other block has the same id, unless it is a copy
    /// with the same rows.
    #[must_use]
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    #[must_use]
    pub(crate) fn rows(&self) -> &[GridRow] {
        &self.rows
    }

    fn changed(&mut self) {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        self.id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let bytes = self.rows.iter().map(GridRow::line_bytes);
        self.longest = bytes.max().unwrap_or_default();
        let spare = self.rows.capacity() - self.rows.len();
        self.charged_bytes = std::mem::size_of::<Self>()
            + self.rows.iter().map(GridRow::charged_bytes).sum::<usize>()
            + spare * std::mem::size_of::<GridRow>();
    }
}

/// The rows of a table: header, delimiter, then body rows.
#[derive(Clone, Debug, Default)]
pub(crate) struct GridRows {
    blocks: Vec<Arc<RowBlock>>,
    /// The index of the row after each block.
    ends: Vec<usize>,
    /// Rows a new block gets.
    block_rows: usize,
}

impl GridRows {
    pub(super) fn new(rows: Vec<GridRow>, columns: usize) -> Self {
        let block_rows =
            (BLOCK_CELLS / columns.max(1)).clamp(*BLOCK_ROWS.start(), *BLOCK_ROWS.end());
        let mut grid = Self {
            blocks: blocks_of(rows, block_rows),
            ends: Vec::new(),
            block_rows,
        };
        grid.count_from(0);
        grid
    }

    #[must_use]
    pub(crate) fn len(&self) -> usize {
        self.ends.last().copied().unwrap_or_default()
    }

    #[must_use]
    pub(crate) fn get(&self, row: usize) -> Option<&GridRow> {
        let (block, within) = self.place(row);
        self.blocks.get(block)?.rows.get(within)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &GridRow> {
        self.blocks.iter().flat_map(|block| &block.rows)
    }

    /// The rows of `rows` that there are.
    pub(crate) fn range(&self, rows: Range<usize>) -> impl Iterator<Item = &GridRow> {
        let (block, within) = self.place(rows.start);
        self.blocks[block.min(self.blocks.len())..]
            .iter()
            .flat_map(|block| &block.rows)
            .skip(within)
            .take(rows.len())
    }

    /// The blocks, in order.
    pub(crate) fn blocks(&self) -> impl Iterator<Item = &RowBlock> {
        self.blocks.iter().map(AsRef::as_ref)
    }

    /// Bytes of the longest line.
    pub(super) fn longest(&self) -> usize {
        let blocks = self.blocks.iter().map(|block| block.longest);
        blocks.max().unwrap_or_default()
    }

    /// The block holding row `row`, and the row's index in it.
    fn place(&self, row: usize) -> (usize, usize) {
        let block = self.ends.partition_point(|&end| end <= row);
        (block, row - self.start_of(block).min(row))
    }

    fn start_of(&self, block: usize) -> usize {
        block
            .checked_sub(1)
            .and_then(|above| self.ends.get(above).copied())
            .unwrap_or_default()
    }

    /// Puts `new` in the place of row `row`, if there is one. Copies its
    /// block first if something else holds it.
    pub(super) fn replace(&mut self, row: usize, new: GridRow) {
        let (block, within) = self.place(row);
        let Some(block) = self.blocks.get_mut(block) else {
            return;
        };
        let block = Arc::make_mut(block);
        if let Some(old) = block.rows.get_mut(within) {
            *old = new;
            block.changed();
        }
    }

    /// Puts `new` in the place of the rows `rows`, which there must be.
    pub(super) fn splice(&mut self, rows: Range<usize>, new: impl Iterator<Item = GridRow>) {
        let last = self.blocks.len().saturating_sub(1);
        let first = self.place(rows.start).0.min(last);
        let end = self.place(rows.end.max(rows.start + 1) - 1).0.min(last) + 1;
        let start = self.start_of(first);
        let mut joined = Vec::new();
        for block in self.blocks.get(first..end).unwrap_or_default() {
            joined.extend(block.rows.iter().cloned());
        }
        joined.splice(rows.start - start..rows.end - start, new);
        let blocks = if joined.len() <= 2 * self.block_rows {
            blocks_of(joined, 2 * self.block_rows)
        } else {
            blocks_of(joined, self.block_rows)
        };
        self.blocks.splice(first..end, blocks);
        self.count_from(first);
    }

    /// Counts the rows again from block `first` on.
    fn count_from(&mut self, first: usize) {
        let mut end = self.start_of(first);
        self.ends.truncate(first);
        for block in &self.blocks[first..] {
            end += block.rows.len();
            self.ends.push(end);
        }
    }

    pub(super) fn charged_bytes(&self) -> usize {
        self.blocks.capacity() * std::mem::size_of::<Arc<RowBlock>>()
            + self.ends.capacity() * std::mem::size_of::<usize>()
            + self
                .blocks
                .iter()
                .map(|block| block.charged_bytes)
                .sum::<usize>()
    }
}

/// `rows` in blocks of `size` rows; no block is empty.
fn blocks_of(rows: Vec<GridRow>, size: usize) -> Vec<Arc<RowBlock>> {
    if rows.is_empty() {
        return Vec::new();
    }
    if rows.len() <= size {
        return vec![Arc::new(RowBlock::new(rows))];
    }
    let mut blocks = Vec::with_capacity(rows.len().div_ceil(size));
    let mut rows = rows.into_iter();
    while rows.len() > 0 {
        let block: Vec<GridRow> = rows.by_ref().take(size).collect();
        blocks.push(Arc::new(RowBlock::new(block)));
    }
    blocks
}

impl Index<usize> for GridRows {
    type Output = GridRow;

    fn index(&self, row: usize) -> &GridRow {
        let (block, within) = self.place(row);
        &self.blocks[block].rows[within]
    }
}

/// The same rows, however they are split into blocks.
impl PartialEq for GridRows {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().eq(other.iter())
    }
}

impl Eq for GridRows {}
