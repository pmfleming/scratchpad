//! Pointer hit-testing in table rows.
//!
//! `leading_space` gaps have no cursor stops of their own, so a table row is
//! hit-tested cell first: a point anywhere in a cell (from the middle of its
//! opening pipe to the middle of its closing pipe) lands inside that cell.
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
    // By the rows' own places: the hidden delimiter row, of no height,
    // holds none.
    let rows = galley
        .rows
        .get(table.galley_row..table.galley_row + table.row_count())?;
    let row = rows
        .iter()
        .position(|placed| placed.min_y() <= pos.y && pos.y < placed.max_y())?;
    let placed = &rows[row];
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
