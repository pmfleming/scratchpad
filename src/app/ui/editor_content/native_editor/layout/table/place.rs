//! Joining the parts of a slice into the editor's one galley.
//!
//! `Galley::concat` puts each part below the one before it. The pieces of a
//! wrapped table line (see `wrapped`) go side by side instead, so once
//! joined every row is placed again. A slice without such a line is exactly
//! what `Galley::concat` makes of it.
use super::PartTable;
use super::wrapped::Parts;
use crate::app::domain::{TableGeometry, TallLine, WrappedRows};
use eframe::egui::{self, Galley, emath::GuiRounding as _, text::LayoutJob};
use std::ops::Range;
use std::sync::Arc;

/// Where a part goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Place {
    /// Below what comes before it.
    Below,
    /// `at` from the top left corner of its table line, which it may end.
    InLine { at: egui::Vec2, ends_line: bool },
}

/// A table line in pieces, as placed.
struct PlacedLine {
    /// Its first part.
    part: usize,
    rows: Range<usize>,
    y: egui::Rangef,
}

/// The rows of `galleys` joined, and the lines in pieces among them. `left`
/// is where each part's table starts (0 but under right-to-left reading
/// order).
pub(super) struct Joined {
    pub(super) galley: Galley,
    /// The first row of each part, and one past the last row.
    part_rows: Vec<usize>,
    lines: Vec<PlacedLine>,
}

impl Joined {
    pub(super) fn new(
        job: Arc<LayoutJob>,
        galleys: &[Arc<Galley>],
        parts: &Parts,
        left: impl Fn(usize) -> f32,
        pixels_per_point: f32,
    ) -> Self {
        let mut part_rows = Vec::with_capacity(galleys.len() + 1);
        part_rows.push(0);
        for galley in galleys {
            part_rows.push(part_rows.last().copied().unwrap_or(0) + galley.rows.len());
        }
        let mut joined = Self {
            galley: Galley::concat(job, galleys, pixels_per_point),
            part_rows,
            lines: Vec::new(),
        };
        if parts.places.iter().any(|place| *place != Place::Below) {
            joined.place(galleys, &parts.places, left);
        }
        joined
    }

    fn place(&mut self, galleys: &[Arc<Galley>], places: &[Place], left: impl Fn(usize) -> f32) {
        let mut top = 0.0;
        // The line being placed: its first part and its lowest edge.
        let mut open: Option<(usize, f32)> = None;
        for (part, (galley, place)) in galleys.iter().zip(places).enumerate() {
            let Place::InLine { at, ends_line } = *place else {
                self.put(part, galley, egui::vec2(0.0, top), true);
                top += galley.rect.height();
                continue;
            };
            self.put(part, galley, at + egui::vec2(left(part), top), ends_line);
            let (first, bottom) = open.unwrap_or((part, top));
            let bottom = bottom.max(top + at.y + galley.rect.height());
            open = Some((first, bottom));
            if ends_line {
                self.lines.push(PlacedLine {
                    part: first,
                    rows: self.part_rows[first]..self.part_rows[part + 1],
                    y: egui::Rangef::new(top, bottom),
                });
                top = bottom;
                open = None;
            }
        }
        self.measure();
    }

    /// Puts the rows of `part` where they are in `galley`, moved by `offset`;
    /// only a part that `ends` its line has a line break after it.
    fn put(&mut self, part: usize, galley: &Galley, offset: egui::Vec2, ends: bool) {
        let pixels_per_point = self.galley.pixels_per_point;
        let rows = self.part_rows[part]..self.part_rows[part + 1];
        for (row, laid) in self.galley.rows[rows].iter_mut().zip(&galley.rows) {
            row.pos = (laid.pos + offset).round_to_pixels(pixels_per_point);
            row.ends_with_newline &= ends;
        }
    }

    /// The galley's bounds, for the rows where they are now.
    fn measure(&mut self) {
        let mut rect = egui::Rect::ZERO;
        let mut mesh = egui::Rect::NOTHING;
        for row in &self.galley.rows {
            rect |= row.rect();
            mesh |= row.visuals.mesh_bounds.translate(row.pos.to_vec2());
        }
        self.galley.rect = rect.round_ui();
        self.galley.mesh_bounds = mesh;
    }

    /// The geometry of `tables`, placed: each table's first galley row, and
    /// where its lines are when some are in pieces.
    pub(super) fn tables(&self, tables: Vec<PartTable>) -> Vec<TableGeometry> {
        tables
            .into_iter()
            .map(|(parts, mut table)| {
                table.galley_row = self.part_rows[parts.start];
                table.wrapped = self.wrapped_rows(&parts, table.row_count()).map(Box::new);
                table
            })
            .collect()
    }

    fn lines_in(&self, parts: &Range<usize>) -> &[PlacedLine] {
        let first = self.lines.partition_point(|line| line.part < parts.start);
        let end = self.lines.partition_point(|line| line.part < parts.end);
        &self.lines[first..end]
    }

    /// Where the `count` lines of the table made of `parts` are; `None` when
    /// each is one row.
    fn wrapped_rows(&self, parts: &Range<usize>, count: usize) -> Option<WrappedRows> {
        let mut tall = self.lines_in(parts).iter().peekable();
        tall.peek()?;
        let first = self.part_rows[parts.start];
        let mut rows = WrappedRows::with_capacity(count);
        let mut row = first;
        let end = self.part_rows[parts.end];
        let mut bottom = 0.0;
        while row < end {
            if let Some(line) = tall.next_if(|line| line.rows.start == row) {
                rows.push(row - first, line.y.min);
                (row, bottom) = (line.rows.end, line.y.max);
            } else {
                let placed = &self.galley.rows[row];
                rows.push(row - first, placed.min_y());
                (row, bottom) = (row + 1, placed.max_y());
            }
        }
        rows.push(end - first, bottom);
        Some(rows)
    }

    /// The lines in pieces of `tables` that take more than one row.
    pub(super) fn tall_lines(&self, tables: &[TableGeometry]) -> Vec<TallLine> {
        let mut lines = Vec::with_capacity(self.lines.len());
        let mut pieces = 0;
        for table in tables {
            let Some(wrapped) = table.wrapped.as_deref() else {
                continue;
            };
            for row in 0..table.row_count() {
                let rows = table.galley_rows(row);
                let Some(first) = self.galley.rows.get(rows.start).filter(|_| rows.len() > 1)
                else {
                    continue;
                };
                let y = wrapped.y_range(row);
                lines.push(TallLine {
                    scroll_row: rows.start - pieces,
                    extra: y.span() - first.rect().height(),
                    rows: rows.clone(),
                    y,
                });
                pieces += rows.len() - 1;
            }
        }
        lines
    }
}
