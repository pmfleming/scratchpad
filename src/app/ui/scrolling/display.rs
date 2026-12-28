//! Display-row viewport pipeline.
//!
//! Phase 3 contract: every editor renders through one viewport-first path.
//! Display rows are the scroll unit (after wrap/folds).
//!
//! The snapshot stores only the row metadata it needs (tops, char ranges,
//! logical-line mapping). It does NOT retain the `egui::Galley` it was built
//! from; the painter constructs an ephemeral galley at paint time from the
//! cached layout. This guarantees we cannot accidentally hold onto a
//! full-document galley behind the snapshot.

use std::ops::Range;

use crate::app::domain::TallLine;
use eframe::egui::Galley;

/// A visual row index after wrap/fold transformations. Distinct type from
/// `LogicalLine` to prevent confusion at call sites.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct DisplayRow(pub(crate) u32);

/// Snapshot of a buffer's wrap-aware display rows. Owned by a view; rebuilt
/// whenever wrap width, font size, or content changes.
#[derive(Clone)]
pub(crate) struct DisplaySnapshot {
    row_height: f32,
    content_height: f32,
    /// The scroll offset the view ends at, when the rows say so exactly
    /// (`extent::end_offset`); negative when they do not.
    end_offset: f32,
    /// Document display row represented by snapshot-local row 0.
    display_row_base: i32,
    /// Row tops in pixels, length = row_count + 1 (last entry = total height).
    row_tops: Vec<f32>,
    /// Logical line number for each display row (for gutter).
    row_logical_lines: Vec<Option<u32>>,
    /// Source char range in the underlying text for each display row.
    row_char_ranges: Vec<Range<u32>>,
}

impl DisplaySnapshot {
    /// Extract row metadata from the given galley. The galley itself is
    /// dropped at the end of this call -- only row metadata is retained.
    /// `top_offset` is how far below its first line the galley is drawn
    /// (see the editor's galley context). A table line of several rows, one of
    /// `tall_lines`, is one display row.
    #[must_use]
    pub(crate) fn from_galley(
        galley: &Galley,
        row_height: f32,
        char_offset_base: usize,
        (logical_line_base, first_document_row): (usize, i64),
        top_offset: f32,
        tall_lines: &[TallLine],
    ) -> Self {
        let pieces: usize = tall_lines.iter().map(|tall| tall.rows.len() - 1).sum();
        let rows = galley.rows.len().saturating_sub(pieces);
        let mut row_tops = Vec::with_capacity(rows + 1);
        let mut row_logical_lines = Vec::with_capacity(rows);
        let mut row_char_ranges: Vec<Range<u32>> = Vec::with_capacity(rows);
        let mut current_logical = saturating_u32(logical_line_base);
        let mut current_char = saturating_u32(char_offset_base);
        let y_base = first_document_row as f32 * row_height + top_offset;

        let mut tall_lines = tall_lines.iter().peekable();
        for (index, row) in galley.rows.iter().enumerate() {
            let row_start = current_char;
            current_char = current_char.saturating_add(saturating_u32(usize::from(
                row.char_count_including_newline(),
            )));
            while tall_lines.next_if(|tall| tall.rows.end <= index).is_some() {}
            let goes_on = tall_lines
                .peek()
                .is_some_and(|tall| tall.rows.start < index);
            if let Some(chars) = row_char_ranges.last_mut().filter(|_| goes_on) {
                chars.end = current_char;
            } else {
                row_tops.push(y_base + row.pos.y);
                row_logical_lines.push(Some(current_logical));
                row_char_ranges.push(row_start..current_char);
            }
            if row.ends_with_newline {
                current_logical = current_logical.saturating_add(1);
            }
        }
        let content_height = y_base + galley.rect.height();
        row_tops.push(content_height);

        Self {
            row_height,
            content_height,
            end_offset: -1.0,
            display_row_base: i32::try_from(first_document_row).unwrap_or(i32::MAX),
            row_tops,
            row_logical_lines,
            row_char_ranges,
        }
    }

    #[must_use]
    pub(crate) fn row_count(&self) -> u32 {
        self.row_logical_lines.len() as u32
    }

    #[must_use]
    pub(crate) fn row_height(&self) -> f32 {
        self.row_height
    }

    #[must_use]
    pub(crate) fn content_height(&self) -> f32 {
        self.content_height
    }

    /// Where scrolling ends, when the rows say so exactly.
    #[must_use]
    pub(crate) fn end_offset(&self) -> Option<f32> {
        (self.end_offset >= 0.0).then_some(self.end_offset)
    }

    /// These rows with what they say about how far the text goes: the scroll
    /// offset it ends at, or the height measured so far.
    #[must_use]
    pub(crate) fn measured(mut self, end_offset: Option<f32>, content_height: f32) -> Self {
        self.end_offset = end_offset.unwrap_or(-1.0);
        self.content_height = content_height;
        self
    }

    #[must_use]
    pub(crate) fn logical_line_for(&self, row: DisplayRow) -> Option<u32> {
        self.row_logical_lines
            .get(row.0 as usize)
            .copied()
            .flatten()
    }

    /// Whether the rows go on to logical line `line` or beyond.
    #[must_use]
    pub(crate) fn reaches_line(&self, line: usize) -> bool {
        let last = self.row_logical_lines.last().copied().flatten();
        last.is_some_and(|last| last as usize >= line)
    }

    #[must_use]
    pub(crate) fn row_top(&self, row: DisplayRow) -> Option<f32> {
        self.row_tops.get(row.0 as usize).copied()
    }

    /// The document row of the first row laid out: its line, less the rows it
    /// is drawn higher.
    #[must_use]
    pub(crate) fn first_document_row(&self) -> i64 {
        i64::from(self.display_row_base)
    }

    /// The first line laid out.
    #[must_use]
    pub(crate) fn first_line(&self) -> Option<u32> {
        self.row_logical_lines.first().copied().flatten()
    }

    /// The last line laid out.
    #[must_use]
    pub(crate) fn last_line(&self) -> Option<u32> {
        self.row_logical_lines.last().copied().flatten()
    }

    /// The first row of `line`, if it is laid out.
    #[must_use]
    pub(crate) fn first_row_of(&self, line: u32) -> Option<u32> {
        let rows = &self.row_logical_lines;
        let row = rows.partition_point(|shown| *shown < Some(line));
        (rows.get(row) == Some(&Some(line))).then_some(row as u32)
    }

    /// How many rows `line` has, as far as it is laid out.
    #[must_use]
    pub(crate) fn rows_of(&self, line: u32) -> u32 {
        let rows = &self.row_logical_lines;
        let first = rows.partition_point(|shown| *shown < Some(line));
        let end = rows.partition_point(|shown| *shown <= Some(line));
        (end - first) as u32
    }

    /// Whether display row `row` has height: the hidden delimiter row of a
    /// grid table has none, so its top is the next row's (the content's end
    /// for the last row).
    #[must_use]
    pub(crate) fn row_has_height(&self, row: DisplayRow) -> bool {
        let index = row.0 as usize;
        self.row_tops
            .get(index..=index + 1)
            .is_some_and(|tops| tops[1] > tops[0])
    }

    #[must_use]
    pub(crate) fn row_char_range(&self, row: DisplayRow) -> Option<Range<u32>> {
        self.row_char_ranges.get(row.0 as usize).cloned()
    }

    /// Locate the snapshot-local display row that contains the given char
    /// offset. Returns `None` when the offset is outside this snapshot's
    /// sliced char range.
    #[must_use]
    pub(crate) fn row_for_char_offset(&self, char_offset: u32) -> Option<DisplayRow> {
        let first = self.row_char_ranges.first()?;
        let last = self.row_char_ranges.last()?;
        if char_offset < first.start || char_offset > last.end {
            return None;
        }
        let position = self
            .row_char_ranges
            .partition_point(|range| range.end <= char_offset);
        let clamped = position.min(self.row_char_ranges.len() - 1);
        Some(DisplayRow(clamped as u32))
    }

    /// Document display row for a snapshot-local row.
    #[must_use]
    pub(crate) fn document_row_for_snapshot_row(&self, row: DisplayRow) -> Option<f32> {
        (row.0 < self.row_count()).then(|| (self.first_document_row() + i64::from(row.0)) as f32)
    }

    #[must_use]
    pub(crate) fn row_for_document_row(&self, document_row: f32) -> Option<DisplayRow> {
        if !document_row.is_finite() || document_row < 0.0 {
            return None;
        }
        let target = document_row.floor() as i64;
        let local = u32::try_from(target - self.first_document_row()).ok()?;
        (local < self.row_count()).then_some(DisplayRow(local))
    }

    #[must_use]
    pub(crate) fn document_row_for_char_offset(&self, char_offset: u32) -> Option<f32> {
        let row = self.row_for_char_offset(char_offset)?;
        self.document_row_for_snapshot_row(row)
    }

    /// Pixel y of the row containing `char_offset` plus the fractional offset
    /// within that row. Useful for cursor-reveal computations driven by a
    /// piece-tree-backed `ScrollAnchor`.
    #[must_use]
    pub(crate) fn pixel_y_for_char_offset(&self, char_offset: u32) -> Option<f32> {
        Some(self.document_row_for_char_offset(char_offset)? * self.row_height)
    }
}

fn saturating_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}
