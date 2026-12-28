//! Moving the caret by rows where table lines have several.
//!
//! A wrapped table line is laid out in pieces side by side, so its galley
//! rows are not below one another in order: the row below a caret is found by
//! where it is on screen instead. Used only while a slice holds such a line;
//! every other layout moves by egui's rows.
use super::hidden_rows;
use super::layout::{caret_x, hit_test, table_left};
use crate::app::domain::{PartedLayout, TableGeometry};
use eframe::egui;
use egui::text::CCursor;
use std::ops::Range;

/// Into the next row, from a row's edge.
const INSIDE: f32 = 0.5;

/// A galley with table lines of several rows.
#[derive(Clone, Copy)]
pub(super) struct TallGalley<'a> {
    pub(super) galley: &'a egui::Galley,
    pub(super) parts: &'a PartedLayout,
}

impl<'a> TallGalley<'a> {
    /// `None` when every line of `galley` is laid out as egui's rows.
    pub(super) fn of(galley: &'a egui::Galley, parts: Option<&'a PartedLayout>) -> Option<Self> {
        let parts = parts.filter(|parts| parts.has_tall_lines())?;
        Some(Self { galley, parts })
    }

    /// Where a caret at `cursor` is drawn.
    pub(super) fn caret(self, cursor: CCursor) -> egui::Rect {
        let at_cell_end = caret_x(self.parts, self.galley, cursor.index.0)
            .and_then(|(row, x)| Some((self.galley.rows.get(row)?, x)));
        match at_cell_end {
            Some((row, x)) => {
                egui::Rect::from_x_y_ranges(egui::Rangef::point(x), row.rect().y_range())
            }
            None => hidden_rows::caret_rect(self.galley, cursor),
        }
    }

    /// The position nearest galley-local `pos`.
    pub(super) fn at(self, pos: egui::Vec2) -> CCursor {
        match hit_test(self.parts, self.galley, pos) {
            Some(hit) => hit.cursor(),
            None => hidden_rows::cursor_at(self.galley, pos, Some(self.parts)),
        }
    }

    /// The caret a row below `cursor` (above it, unless `down`) nearest x
    /// `goal`, and that x. `None` past the galley's rows.
    pub(super) fn step(
        self,
        cursor: CCursor,
        down: bool,
        goal: Option<f32>,
    ) -> Option<(CCursor, Option<f32>)> {
        let caret = self.caret(cursor);
        let x = goal.unwrap_or(caret.center().x);
        let mut y = beside(caret.y_range(), down);
        // A cell with fewer rows than its line has none below its last.
        for _ in 0..2 {
            if !self.galley.rect.y_range().contains(y) {
                return None;
            }
            let to = self.at(egui::vec2(x, y));
            if self.is_past(to, caret, down) {
                return Some((to, Some(x)));
            }
            let line = self
                .parts
                .tall_lines
                .iter()
                .find(|line| line.y.contains(y))?;
            y = beside(line.y, down);
        }
        None
    }

    /// The caret `distance` points below `cursor` (above it when negative)
    /// nearest x `goal`, what is left of the distance past the galley's last
    /// (first) row, and that x.
    pub(super) fn page(
        self,
        cursor: CCursor,
        distance: f32,
        goal: Option<f32>,
    ) -> (CCursor, f32, f32) {
        let caret = self.caret(cursor);
        let x = goal.unwrap_or(caret.center().x);
        let y = self.galley.rect.y_range();
        let wanted = caret.center().y + distance;
        let reached = wanted.clamp(y.min + INSIDE, y.max - INSIDE);
        let to = self.at(egui::vec2(x, reached));
        let down = distance > 0.0;
        // In a cell with fewer rows than its line that can be where it was:
        // then on past the line.
        let on = self
            .parts
            .tall_lines
            .iter()
            .find(|line| line.y.contains(reached))
            .filter(|_| !self.is_past(to, caret, down))
            .map(|line| beside(line.y, down))
            .filter(|on| y.contains(*on));
        match on {
            Some(on) => (self.at(egui::vec2(x, on)), 0.0, x),
            None => (to, wanted - reached, x),
        }
    }

    /// Whether a caret at `to` is drawn below `from` (above it, unless
    /// `down`).
    fn is_past(self, to: CCursor, from: egui::Rect, down: bool) -> bool {
        let y = self.caret(to).center().y;
        if down { y > from.max.y } else { y < from.min.y }
    }
}

/// Just below `y`, or above it.
fn beside(y: egui::Rangef, down: bool) -> f32 {
    if down { y.max + INSIDE } else { y.min - INSIDE }
}

/// The caret's cell in a table, for moving through its rows.
pub(super) struct CellRows<'a> {
    pub(super) tall: TallGalley<'a>,
    pub(super) table: &'a TableGeometry,
    pub(super) row: usize,
    pub(super) column: usize,
}

impl<'a> CellRows<'a> {
    /// The cell holding galley char `index`.
    pub(super) fn at(tall: TallGalley<'a>, index: usize) -> Option<Self> {
        let table = tall.parts.table_of_char(index)?;
        let (row, column) = table.cell_of_char(index)?;
        Some(Self {
            tall,
            table,
            row,
            column,
        })
    }

    /// The caret a row below `cursor` (above it, unless `down`) in this
    /// cell, or in the same column of the table's row `next` (among the
    /// slice's rows), nearest x `goal`; that x, and the cell. `None` when
    /// both rows are plain ones, or `next` is not laid out: characters are
    /// counted there.
    pub(super) fn step(
        &self,
        cursor: CCursor,
        down: bool,
        next: Option<usize>,
        goal: Option<f32>,
    ) -> Option<CellStep> {
        let caret = self.tall.caret(cursor);
        let x = goal.unwrap_or(caret.center().x);
        if let Some(step) = self.step_inside(caret, down, x) {
            return Some(step);
        }
        let next = next.filter(|next| self.is_tall(self.row) || self.is_tall(*next))?;
        let line = self.table.y_range(self.tall.galley, next)?;
        let y = if down {
            line.min + INSIDE
        } else {
            line.max - INSIDE
        };
        Some(CellStep {
            to: self.nearest(x, y)?,
            x,
            cell: self.table.cell(next, self.column)?,
            next: true,
        })
    }
}

impl CellRows<'_> {
    fn is_tall(&self, row: usize) -> bool {
        self.table.galley_rows(row).len() > 1
    }

    /// The step from `caret` to another row of its cell, if it has one there.
    fn step_inside(&self, caret: egui::Rect, down: bool, x: f32) -> Option<CellStep> {
        if !self.is_tall(self.row) {
            return None;
        }
        let line = self.table.y_range(self.tall.galley, self.row)?;
        let y = beside(caret.y_range(), down);
        let to = self.nearest(x, y)?;
        let moves = line.contains(y) && self.tall.is_past(to, caret, down);
        moves.then_some(CellStep {
            to,
            x,
            cell: self.table.cell(self.row, self.column)?,
            next: false,
        })
    }

    /// The position nearest galley-local x `x` at `y` in the caret's column:
    /// the x kept from before may be another's by now.
    fn nearest(&self, x: f32, y: f32) -> Option<CCursor> {
        let left = table_left(self.table, self.tall.galley)?;
        let pipe = |pipe| Some(left + self.table.line_x(pipe)?);
        let (from, to) = (pipe(self.column)?, pipe(self.column + 1)?);
        let x = x.min(to - INSIDE).max(from + INSIDE);
        Some(self.tall.at(egui::vec2(x, y)))
    }
}

/// Where a caret moves in a table with wrapped cells.
pub(super) struct CellStep {
    pub(super) to: CCursor,
    pub(super) x: f32,
    /// The galley chars of the cell it is in.
    pub(super) cell: Range<usize>,
    /// Whether that is the next row's.
    pub(super) next: bool,
}
