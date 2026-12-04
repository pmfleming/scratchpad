//! What the stored table geometry answers about a joined galley: where the
//! caret goes at a cell's end, the cell an IME preedit is clipped to, the
//! grid lines, and whether the galley's pipes are where the geometry says.
use crate::app::domain::{PartedLayout, TableGeometry};
use eframe::egui;

/// For a caret at a cell's end: its galley row and x, against the cell's
/// last content glyph (the opening pipe for an empty cell) rather than the
/// closing pipe across the gap. `None` anywhere else.
pub(in crate::app::ui::editor_content::native_editor) fn caret_x(
    parts: &PartedLayout,
    galley: &egui::Galley,
    index: usize,
) -> Option<(usize, f32)> {
    let table = parts.table_of_char(index)?;
    let row = table.row_of_char(index)?;
    table.row_cells(row).iter().find(|cell| cell.end == index)?;
    let placed = galley.rows.get(table.galley_row + row)?;
    let glyph = placed.glyphs.get(
        index
            .checked_sub(1)?
            .checked_sub(*table.row_starts.get(row)?)?,
    )?;
    Some((
        table.galley_row + row,
        placed.pos.x + glyph.pos.x + glyph.advance_width,
    ))
}

/// The galley-local rectangle of the cell holding a caret at `index`.
pub(in crate::app::ui::editor_content::native_editor) fn cell_rect(
    parts: &PartedLayout,
    galley: &egui::Galley,
    index: usize,
) -> Option<egui::Rect> {
    let table = parts.table_of_char(index)?;
    let (row, column) = table.cell_of_char(index)?;
    let placed = galley.rows.get(table.galley_row + row)?;
    Some(egui::Rect::from_min_max(
        egui::pos2(placed.pos.x + table.pipe_centre(column)?, placed.min_y()),
        egui::pos2(
            placed.pos.x + table.pipe_centre(column + 1)?,
            placed.max_y(),
        ),
    ))
}

/// True when every pipe of every table row sits where the geometry puts it.
/// False means the widths behind the geometry no longer match the fonts.
pub(super) fn aligned(parts: &PartedLayout, galley: &egui::Galley, pixels_per_point: f32) -> bool {
    let tolerance = 0.51 / pixels_per_point.max(f32::EPSILON);
    parts
        .tables
        .iter()
        .all(|table| (0..table.row_count()).all(|row| row_aligned(table, galley, row, tolerance)))
}

fn row_aligned(table: &TableGeometry, galley: &egui::Galley, row: usize, tolerance: f32) -> bool {
    let (Some(placed), Some(&start)) = (
        galley.rows.get(table.galley_row + row),
        table.row_starts.get(row),
    ) else {
        return false;
    };
    let pipes = std::iter::once(start).chain(table.row_cells(row).iter().map(|cell| cell.end));
    pipes.zip(&table.pipe_x).all(|(index, expected)| {
        placed
            .glyphs
            .get(index - start)
            .is_some_and(|glyph| glyph.chr == '|' && (glyph.pos.x - expected).abs() <= tolerance)
    })
}

/// Paints the grid lines of every table: a line through each pipe, the
/// outer border, a rule through the delimiter row and one between body
/// rows. `offset` is the galley's screen position.
pub(in crate::app::ui::editor_content::native_editor) fn paint_grid(
    parts: &PartedLayout,
    galley: &egui::Galley,
    painter: &egui::Painter,
    offset: egui::Vec2,
    color: egui::Color32,
) {
    let pixels_per_point = painter.pixels_per_point();
    let stroke = egui::Stroke::new(1.0 / pixels_per_point, color);
    let snap = |value: f32| ((value * pixels_per_point).floor() + 0.5) / pixels_per_point;
    for table in &parts.tables {
        let rows = galley
            .rows
            .get(table.galley_row..table.galley_row + table.row_count());
        let (Some(first), Some(last)) = (rows.and_then(<[_]>::first), rows.and_then(<[_]>::last))
        else {
            continue;
        };
        let left = first.pos.x;
        let x = |pipe: usize| {
            table
                .pipe_centre(pipe)
                .map(|centre| snap(left + centre + offset.x))
        };
        let (Some(start), Some(end)) = (x(0), x(table.columns)) else {
            continue;
        };
        let (top, bottom) = (first.min_y() + offset.y, last.max_y() + offset.y);
        for pipe in 0..=table.columns {
            if let Some(x) = x(pipe) {
                painter.line_segment([egui::pos2(x, top), egui::pos2(x, bottom)], stroke);
            }
        }
        for (offset_row, placed) in rows.into_iter().flatten().enumerate() {
            if let Some(y) = rule_y(table.first_row + offset_row, placed) {
                let y = snap(y + offset.y);
                painter.line_segment([egui::pos2(start, y), egui::pos2(end, y)], stroke);
            }
        }
        if table.first_row + table.row_count() == table.table_rows {
            let y = snap(bottom);
            painter.line_segment([egui::pos2(start, y), egui::pos2(end, y)], stroke);
        }
    }
}

/// The galley y of the horizontal rule a table row starts with, if any: the
/// top border above the header, a rule through the middle of the delimiter
/// row, and a rule above every body row but the first.
fn rule_y(row: usize, placed: &egui::epaint::text::PlacedRow) -> Option<f32> {
    match row {
        1 => Some(f32::midpoint(placed.min_y(), placed.max_y())),
        2 => None,
        _ => Some(placed.min_y()),
    }
}
