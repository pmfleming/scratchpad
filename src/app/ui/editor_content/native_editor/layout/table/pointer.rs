//! Pointer hit-testing in table rows.
//!
//! `leading_space` gaps have no cursor stops of their own, so a table row is
//! hit-tested cell first: a point anywhere in a cell (from the middle of its
//! opening pipe to the middle of its closing pipe) lands inside that cell.
use super::geometry::{left, row_pieces};
use crate::app::domain::{PartedLayout, TableGeometry};
use eframe::egui;
use std::ops::Range;

/// A pointer position resolved inside a table cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app::ui::editor_content::native_editor) struct CellHit {
    /// Galley char index of the position.
    pub(in crate::app::ui::editor_content::native_editor) index: usize,
    /// It is at the start of a wrapped row, not at the end of the one above.
    pub(in crate::app::ui::editor_content::native_editor) starts_row: bool,
    /// Galley char range of the cell.
    pub(in crate::app::ui::editor_content::native_editor) cell: Range<usize>,
}

impl CellHit {
    pub(in crate::app::ui::editor_content::native_editor) fn cursor(&self) -> egui::text::CCursor {
        egui::text::CCursor {
            index: egui::text::CharIndex(self.index),
            prefer_next_row: self.starts_row,
        }
    }
}

/// The cell under galley-local `pos`, and the nearest position inside it:
/// the first glyph whose centre is right of the pointer, else the cell's
/// end. `None` outside every table row.
pub(in crate::app::ui::editor_content::native_editor) fn hit_test(
    parts: &PartedLayout,
    galley: &egui::Galley,
    pos: egui::Vec2,
) -> Option<CellHit> {
    parts
        .tables
        .iter()
        .find_map(|table| table_hit(table, galley, pos))
}

fn table_hit(table: &TableGeometry, galley: &egui::Galley, pos: egui::Vec2) -> Option<CellHit> {
    // By the rows' own places: the hidden delimiter row, of no height,
    // holds none.
    let row = (0..table.row_count()).find(|row| {
        table
            .y_range(galley, *row)
            .is_some_and(|y| y.min <= pos.y && pos.y < y.max)
    })?;
    let x = pos.x - left(table, galley)?;
    let column = (0..table.columns)
        .find(|column| table.line_x(column + 1).is_some_and(|centre| x < centre))
        .unwrap_or(table.columns.saturating_sub(1));
    let cell = table.cell(row, column)?;
    let (index, starts_row) = cell_position(table, galley, row, &cell, pos);
    Some(CellHit {
        index,
        starts_row,
        cell,
    })
}

/// The position in `cell` of slice row `row` nearest galley-local `pos`: on
/// the last of its rows that starts above it. Whether that starts a row, too.
fn cell_position(
    table: &TableGeometry,
    galley: &egui::Galley,
    row: usize,
    cell: &Range<usize>,
    pos: egui::Vec2,
) -> (usize, bool) {
    let holds = |chars: &Range<usize>| chars.start < cell.end && cell.start < chars.end;
    let pieces = || row_pieces(table, galley, row).filter(|(_, chars)| holds(chars));
    let tops = || pieces().map(|(galley_row, _)| galley.rows[galley_row].min_y());
    // Its first row starts up to half a pixel below the line it is in.
    let first = tops().fold(f32::INFINITY, f32::min);
    let top = tops().filter(|top| *top <= pos.y).fold(first, f32::max);
    let on_row = |galley_row: usize| galley.rows[galley_row].min_y() == top;
    let mut last = None;
    for (galley_row, chars) in pieces().filter(|(galley_row, _)| on_row(*galley_row)) {
        let placed = &galley.rows[galley_row];
        for index in chars.start.max(cell.start)..chars.end.min(cell.end) {
            let glyph = &placed.glyphs[index - chars.start];
            // Padding brought together: blanks nearer than they are wide.
            let next = placed.glyphs.get(index + 1 - chars.start);
            let right = (glyph.pos.x + glyph.advance_width)
                .min(next.map_or(f32::INFINITY, |next| next.pos.x));
            if pos.x - placed.pos.x < f32::midpoint(glyph.pos.x, right) {
                return (index, index == chars.start);
            }
            last = Some(index);
        }
    }
    // Past the row's last glyph: after it.
    (last.map_or(cell.end, |last| last + 1), false)
}
