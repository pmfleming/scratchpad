//! A slice laid out in parts, kept beside its galley in the layout cache.
//!
//! With Markdown on, a slice holding grid tables is laid out as runs of
//! ordinary text (wrapped at the pane width) and one part per table (never
//! wrapped), joined with `Galley::concat` into the editor's one galley. The
//! joined galley's own job cannot rebuild it, so the cache keeps the part
//! jobs, laid out and joined again when egui's fonts changed (see
//! `FontsEpoch`), and the tables' geometry, which hit-testing, the caret and
//! grid painting use.
use eframe::egui;
use std::ops::Range;
use std::sync::Arc;

pub struct PartedLayout {
    /// One job per part, in order. A part has no trailing line break: the
    /// break between two parts belongs to neither.
    pub(crate) part_jobs: Vec<Arc<egui::text::LayoutJob>>,
    /// The joined galley's job: the slice text in one section.
    pub(crate) joined_job: Arc<egui::text::LayoutJob>,
    /// The grid tables of the slice, in order.
    pub(crate) tables: Vec<TableGeometry>,
    /// Grid tables of the slice drawn as plain source (unwrapped) because
    /// their first layout did not fit the frame's budget. A layout with any
    /// is provisional: it is not cached, and the next frame lays the slice
    /// out again.
    pub(crate) deferred: usize,
    /// One key per grid row laid out (its text, font and scale), sorted: the
    /// rows the next layout finds laid out already (see the table budget).
    pub(crate) row_keys: Vec<u64>,
    /// Document lines of the tables' hidden delimiter rows in the slice
    /// (grids and deferred tables), sorted: rows of no height.
    pub(crate) hidden_lines: Vec<usize>,
}

/// One grid table as laid out in a slice: the rows of the table that are in
/// the slice, one galley row each. Char indices and positions are the
/// galley's (the slice's chars, galley-local points).
#[derive(Clone, Debug, PartialEq)]
pub struct TableGeometry {
    /// Document line of the table's header row.
    pub(crate) first_line: usize,
    /// Index, among the table's rows, of the first row in the slice.
    pub(crate) first_row: usize,
    /// Rows the whole table has.
    pub(crate) table_rows: usize,
    /// The table is so large that working in it may be slow.
    pub(crate) may_be_slow: bool,
    /// Galley row of the first row in the slice; the others follow.
    pub(crate) galley_row: usize,
    /// Galley char index where each row in the slice starts (its opening
    /// pipe).
    pub(crate) row_starts: Vec<usize>,
    /// Galley char ranges of the cells, between the pipes, `columns` per row.
    pub(crate) cells: Vec<Range<usize>>,
    pub(crate) columns: usize,
    /// Left edge of each pipe glyph: `columns + 1` per row, the same on every
    /// row. Rows start at x = 0.
    pub(crate) pipe_x: Vec<f32>,
    /// Advance width of a pipe.
    pub(crate) pipe_width: f32,
    /// The colour of a search match in the hidden delimiter row, which the
    /// rule under the header is drawn in; `None` without one.
    pub(crate) rule_mark: Option<egui::Color32>,
}

impl TableGeometry {
    /// Rows of the table in the slice.
    #[must_use]
    pub(crate) fn row_count(&self) -> usize {
        self.row_starts.len()
    }

    /// The slice row of the table's delimiter row, which has no height in
    /// the galley, if the slice holds it.
    #[must_use]
    pub(crate) fn hidden_row(&self) -> Option<usize> {
        1usize
            .checked_sub(self.first_row)
            .filter(|row| *row < self.row_count())
    }

    /// Galley char range of cell `column` of slice row `row`.
    #[must_use]
    pub(crate) fn cell(&self, row: usize, column: usize) -> Option<Range<usize>> {
        (column < self.columns)
            .then(|| self.cells.get(row * self.columns + column).cloned())
            .flatten()
    }

    /// The cells of slice row `row`.
    #[must_use]
    pub(crate) fn row_cells(&self, row: usize) -> &[Range<usize>] {
        let start = (row * self.columns).min(self.cells.len());
        let end = (start + self.columns).min(self.cells.len());
        &self.cells[start..end]
    }

    /// The slice row holding galley char `index`: from its opening pipe to
    /// just after its closing pipe.
    #[must_use]
    pub(crate) fn row_of_char(&self, index: usize) -> Option<usize> {
        let row = self.row_starts.partition_point(|start| *start <= index);
        let row = row.checked_sub(1)?;
        let end = self.row_cells(row).last()?.end;
        (index <= end + 1).then_some(row)
    }

    /// The slice row and column of the cell holding galley char `index`
    /// (a position from just after its opening pipe to its closing pipe).
    #[must_use]
    pub(crate) fn cell_of_char(&self, index: usize) -> Option<(usize, usize)> {
        let row = self.row_of_char(index)?;
        let column = self
            .row_cells(row)
            .iter()
            .position(|cell| cell.start <= index && index <= cell.end)?;
        Some((row, column))
    }

    /// Galley x of the centre of pipe `pipe` (0 is the opening pipe).
    #[must_use]
    pub(crate) fn pipe_centre(&self, pipe: usize) -> Option<f32> {
        Some(self.pipe_x.get(pipe)? + self.pipe_width * 0.5)
    }

    /// Width of a row, from the opening pipe's left edge to the closing
    /// pipe's right edge.
    #[must_use]
    pub(crate) fn width(&self) -> f32 {
        self.pipe_x.last().copied().unwrap_or_default() + self.pipe_width
    }
}

impl PartedLayout {
    /// How far below its line the slice's galley is drawn with the view's
    /// top at content y `top`, lines `row_height` apart in scrolling and
    /// rows `laid_height` tall in the galley: a row for each hidden row
    /// above the top (so the first line in view is where plain text puts
    /// it), part of one for a hidden row the top is passing.
    #[must_use]
    pub(crate) fn hidden_offset(&self, top: f32, row_height: f32, laid_height: f32) -> f32 {
        if row_height <= 0.0 {
            return 0.0;
        }
        let passed = |line: usize| (top - line as f32 * row_height).clamp(0.0, row_height);
        let rows: f32 = self.hidden_lines.iter().map(|line| passed(*line)).sum();
        rows * laid_height / row_height
    }

    /// The table holding galley char `index` in a row, if any.
    #[must_use]
    pub(crate) fn table_of_char(&self, index: usize) -> Option<&TableGeometry> {
        self.tables
            .iter()
            .find(|table| table.row_of_char(index).is_some())
    }

    /// Width of the widest table's rows (galley-local, from x = 0).
    #[must_use]
    pub(crate) fn table_width(&self) -> f32 {
        self.tables
            .iter()
            .map(TableGeometry::width)
            .fold(0.0, f32::max)
    }

    /// The tables' line identities after rows were added (`delta` > 0) or
    /// removed in the table whose header is on line `edited`: that table has
    /// `delta` more rows and every later table starts `delta` lines further
    /// down. The parts and geometry are kept as they were laid out; only
    /// header lines and row counts change, which is what identifies a drawn
    /// table until the next layout.
    #[must_use]
    pub(crate) fn with_rows_moved(&self, edited: usize, delta: isize) -> Self {
        let tables = self
            .tables
            .iter()
            .map(|table| {
                let mut table = table.clone();
                if table.first_line > edited {
                    table.first_line = table.first_line.saturating_add_signed(delta);
                } else if table.first_line == edited {
                    table.table_rows = table.table_rows.saturating_add_signed(delta);
                }
                table
            })
            .collect();
        Self {
            part_jobs: self.part_jobs.clone(),
            joined_job: Arc::clone(&self.joined_job),
            tables,
            deferred: self.deferred,
            row_keys: self.row_keys.clone(),
            hidden_lines: self
                .hidden_lines
                .iter()
                .map(|line| {
                    if *line > edited + 1 {
                        line.saturating_add_signed(delta)
                    } else {
                        *line
                    }
                })
                .collect(),
        }
    }

    /// Bytes this layout holds besides its galley, for the layout budget.
    #[must_use]
    pub(crate) fn approximate_bytes(&self) -> usize {
        let jobs: usize = self
            .part_jobs
            .iter()
            .chain(std::iter::once(&self.joined_job))
            .map(|job| {
                job.text.len()
                    + job.sections.len() * std::mem::size_of::<egui::text::LayoutSection>()
            })
            .sum();
        let tables: usize = self
            .tables
            .iter()
            .map(|table| {
                (table.cells.len() + table.row_starts.len()) * std::mem::size_of::<Range<usize>>()
                    + table.pipe_x.len() * std::mem::size_of::<f32>()
            })
            .sum();
        jobs + tables
            + self.row_keys.len() * std::mem::size_of::<u64>()
            + self.hidden_lines.len() * std::mem::size_of::<usize>()
    }
}
