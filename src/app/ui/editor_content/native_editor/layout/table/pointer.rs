//! Pointer hit-testing in table rows.
//!
//! `leading_space` gaps have no cursor stops of their own, so a table row is
//! hit-tested cell first: a point anywhere in a cell (from the middle of its
//! opening pipe to the middle of its closing pipe) lands inside that cell.
use super::geometry::band;
use crate::app::domain::{PartedLayout, TableGeometry};
use eframe::egui;
use std::ops::Range;

/// A pointer position resolved inside a table cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app::ui::editor_content::native_editor) struct CellHit {
    /// Galley char index of the position.
    pub(in crate::app::ui::editor_content::native_editor) index: usize,
    /// Galley char range of the cell.
    pub(in crate::app::ui::editor_content::native_editor) cell: Range<usize>,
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
    // By the rows' places in the grid: the text of some is moved.
    let row = (0..table.row_count()).find(|&row| {
        band(table, galley, row).is_some_and(|band| band.min <= pos.y && pos.y < band.max)
    })?;
    let row = off_delimiter_row(table, galley, row, pos.y);
    let placed = galley.rows.get(table.galley_row + row)?;
    let x = pos.x - placed.pos.x;
    let column = (0..table.columns)
        .find(|column| {
            table
                .pipe_centre(column + 1)
                .is_some_and(|centre| x < centre)
        })
        .unwrap_or(table.columns.saturating_sub(1));
    let cell = table.cell(row, column)?;
    let row_start = *table.row_starts.get(row)?;
    let index = cell
        .clone()
        .find(|index| {
            placed
                .glyphs
                .get(index - row_start)
                .is_some_and(|glyph| x < glyph.logical_rect().center().x)
        })
        .unwrap_or(cell.end);
    Some(CellHit { index, cell })
}

/// The caret never rests in the hidden delimiter row: a point in its upper
/// half goes to the header row, in its lower half to the first body row
/// (whichever of them the slice holds).
fn off_delimiter_row(table: &TableGeometry, galley: &egui::Galley, row: usize, y: f32) -> usize {
    if table.first_row + row != 1 {
        return row;
    }
    let upper = galley
        .rows
        .get(table.galley_row + row)
        .is_some_and(|placed| y < f32::midpoint(placed.min_y(), placed.max_y()));
    let above = row.checked_sub(1);
    let below = (row + 1 < table.row_count()).then_some(row + 1);
    let (first, second) = if upper {
        (above, below)
    } else {
        (below, above)
    };
    first.or(second).unwrap_or(row)
}
