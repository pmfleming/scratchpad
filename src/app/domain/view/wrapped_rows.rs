//! Table lines of several rows (see the table layout's `wrapped`), and
//! scrolling past them.
//!
//! A view's scroll offset counts scroll rows, each `row_height`: the lines
//! above the slice laid out, and in it the rows of its text, but every table
//! line is one row, whatever it is laid out as. `first_row` is the slice's
//! first, which the rows kept here are counted from. A hidden line of no height and a line of several
//! rows are then passed in one line's worth of offset, so the slice is drawn
//! with an offset of its own that brings the first line in view to where its
//! line puts it (`PartedLayout::rows_offset`), and a move of so many
//! points on screen (the wheel, a caret to reveal) is turned into the scroll
//! offset it takes (`PartedLayout::travel`).
use super::parted_layout::{PartedLayout, TableGeometry};
use eframe::egui;
use std::ops::Range;

/// Where the lines of a table are when some of them have several rows.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct WrappedRows {
    /// The first galley row of each line, counted from the table's first,
    /// and one past the last row.
    first: Vec<usize>,
    /// Galley y of the top of each line, and of the table's bottom.
    tops: Vec<f32>,
}

impl WrappedRows {
    pub(crate) fn with_capacity(lines: usize) -> Self {
        Self {
            first: Vec::with_capacity(lines + 1),
            tops: Vec::with_capacity(lines + 1),
        }
    }

    /// Adds a line (last, the end of the table).
    pub(crate) fn push(&mut self, first_row: usize, top: f32) {
        self.first.push(first_row);
        self.tops.push(top);
    }

    /// Galley y of the table's line `line`.
    pub(crate) fn y_range(&self, line: usize) -> egui::Rangef {
        match self.tops.get(line..line + 2) {
            Some(tops) => egui::Rangef::new(tops[0], tops[1]),
            None => egui::Rangef::NOTHING,
        }
    }

    fn rows(&self, line: usize) -> Range<usize> {
        self.first
            .get(line..line + 2)
            .map_or(0..0, |first| first[0]..first[1])
    }

    pub(super) fn bytes(&self) -> usize {
        self.first.len() * std::mem::size_of::<(usize, f32)>()
    }
}

/// A table line laid out as several rows.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TallLine {
    /// Its scroll row.
    pub(crate) scroll_row: usize,
    /// Its galley rows.
    pub(crate) rows: Range<usize>,
    /// Galley y.
    pub(crate) y: egui::Rangef,
    /// How much taller than one row it is.
    pub(crate) extra: f32,
}

impl TableGeometry {
    /// The galley rows of slice row `row`: one, unless it is wrapped.
    #[must_use]
    pub(crate) fn galley_rows(&self, row: usize) -> Range<usize> {
        let rows = match &self.wrapped {
            None => row..row + 1,
            Some(wrapped) => wrapped.rows(row),
        };
        self.galley_row + rows.start..self.galley_row + rows.end
    }

    /// The slice row that `tall` is, if it is one of this table's.
    #[must_use]
    pub(crate) fn row_of_tall(&self, tall: &TallLine) -> Option<usize> {
        let first = tall.rows.start.checked_sub(self.galley_row)?;
        let rows = &self.wrapped.as_ref()?.first;
        let row = rows.binary_search(&first).ok()?;
        (row < self.row_count()).then_some(row)
    }

    /// Galley y of slice row `row`.
    #[must_use]
    pub(crate) fn y_range(&self, galley: &egui::Galley, row: usize) -> Option<egui::Rangef> {
        if row >= self.row_count() {
            return None;
        }
        if let Some(wrapped) = &self.wrapped {
            return Some(wrapped.y_range(row));
        }
        let placed = galley.rows.get(self.galley_row + row)?;
        Some(egui::Rangef::new(placed.min_y(), placed.max_y()))
    }
}

impl PartedLayout {
    /// How far below its line the slice's galley is drawn with the view's
    /// top at content y `top`, scroll rows `row_height` apart in scrolling and
    /// rows `laid_height` tall in the galley, so that the first line in view
    /// is where plain text puts it: down a row for each hidden row above the
    /// top, up by what each taller line above it has over a row, and in
    /// proportion for the line the top is passing.
    #[must_use]
    pub(crate) fn rows_offset(
        &self,
        top: f32,
        first_row: i64,
        (row_height, laid_height): (f32, f32),
    ) -> f32 {
        if row_height <= 0.0 {
            return 0.0;
        }
        let passed =
            |row: usize| (top - scroll_y(first_row, row, row_height)).clamp(0.0, row_height);
        let hidden: f32 = self.hidden_rows.iter().map(|row| passed(*row)).sum();
        let tall: f32 = self
            .tall_lines
            .iter()
            .map(|tall| passed(tall.scroll_row) * tall.extra)
            .sum();
        (hidden * laid_height - tall) / row_height
    }

    /// The table line of several rows that galley row `row` is one of.
    #[must_use]
    pub(crate) fn tall_line_of_row(&self, row: usize) -> Option<&TallLine> {
        let next = self.tall_lines.partition_point(|tall| tall.rows.end <= row);
        self.tall_lines
            .get(next)
            .filter(|tall| tall.rows.start <= row)
    }

    /// How much room rows `height` tall in the galley take in scrolling.
    #[must_use]
    pub(crate) fn scrolled_height(&self, height: f32, row_height: f32) -> f32 {
        let tall: f32 = self.tall_lines.iter().map(|tall| tall.extra).sum();
        height + self.hidden_rows.len() as f32 * row_height - tall
    }

    /// Whether scrolling has lines of several rows to pass.
    #[must_use]
    pub(crate) fn has_tall_lines(&self) -> bool {
        !self.tall_lines.is_empty()
    }

    /// The scroll offset at which what is on screen at `top` has moved by
    /// `distance` points (up when positive), lines `row_height` apart.
    #[must_use]
    pub(crate) fn travel(&self, top: f32, distance: f32, first_row: i64, row_height: f32) -> f32 {
        if row_height <= 0.0 || self.tall_lines.is_empty() {
            return top + distance;
        }
        let y = |row: usize| scroll_y(first_row, row, row_height);
        let mut uneven: Vec<(f32, f32)> = self
            .tall_lines
            .iter()
            .map(|tall| (y(tall.scroll_row), 1.0 + tall.extra / row_height))
            .chain(self.hidden_rows.iter().map(|row| (y(*row), 0.0)))
            .collect();
        uneven.sort_by(|a, b| a.0.total_cmp(&b.0));
        // Backwards is forwards on the mirrored lines.
        if distance < 0.0 {
            for (start, _) in &mut uneven {
                *start = -*start - row_height;
            }
            uneven.reverse();
            return -travel_forward(-top, -distance, row_height, &uneven);
        }
        travel_forward(top, distance, row_height, &uneven)
    }
}

/// Content y of scroll row `row` of a slice whose first is `first_row`.
fn scroll_y(first_row: i64, row: usize, row_height: f32) -> f32 {
    (first_row + row as i64) as f32 * row_height
}

/// `at` moved forward by `distance` on screen: one to one, but over each
/// line of `uneven` (its start, and how much faster it passes), in order.
fn travel_forward(at: f32, distance: f32, row_height: f32, uneven: &[(f32, f32)]) -> f32 {
    let mut at = at;
    let mut left = distance;
    for &(start, speed) in uneven {
        let end = start + row_height;
        if end <= at {
            continue;
        }
        let before = (start - at).max(0.0);
        if left < before {
            break;
        }
        left -= before;
        at = at.max(start);
        let across = (end - at) * speed;
        if left < across {
            return at + left / speed;
        }
        left -= across;
        at = end;
    }
    at + left
}

#[cfg(test)]
mod tests {
    use super::{PartedLayout, TallLine};
    use eframe::egui;

    fn layout(tall: &[(usize, f32)], hidden: &[usize]) -> PartedLayout {
        PartedLayout {
            part_jobs: Vec::new(),
            joined_job: std::sync::Arc::default(),
            tables: Vec::new(),
            deferred: 0,
            row_keys: Vec::new(),
            hidden_rows: hidden.to_vec(),
            may_grow: false,
            tall_lines: tall
                .iter()
                .map(|&(scroll_row, extra)| TallLine {
                    scroll_row,
                    rows: 0..0,
                    y: egui::Rangef::NOTHING,
                    extra,
                })
                .collect(),
        }
    }

    /// Going by `travel`, what is on screen moves by the distance asked for,
    /// through tall lines, past hidden ones and back.
    #[test]
    fn travel_moves_the_screen_by_the_distance() {
        let parts = layout(&[(3, 60.0), (5, 1980.0), (6, 20.0)], &[4, 8]);
        // Where a line drawn at y 0 of the slice is on screen.
        let shown = |top: f32| parts.rows_offset(top, 0, (20.0, 20.0)) - top;
        for start in [0.0, 55.0, 61.0, 90.0, 100.5, 119.0, 130.0, 300.0] {
            for distance in [0.0, 1.0, 7.0, 33.0, 250.0, 1500.0, 5000.0] {
                let there = parts.travel(start, distance, 0, 20.0);
                let moved = shown(start) - shown(there);
                assert!(
                    (moved - distance).abs() < 0.05,
                    "{start} {distance}: {moved}"
                );
                let back = parts.travel(there, -distance, 0, 20.0);
                assert!(
                    (shown(back) - shown(start)).abs() < 0.05,
                    "{start} {distance}"
                );
            }
        }
    }

    #[test]
    fn without_tall_lines_the_offset_is_the_distance() {
        let parts = layout(&[], &[1]);
        assert_eq!(parts.travel(15.0, 40.0, 0, 20.0), 55.0);
        assert_eq!(parts.rows_offset(30.0, 0, (20.0, 21.0)), 10.5);
    }
}
