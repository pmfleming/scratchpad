//! What the stored table geometry answers about a joined galley: where the
//! caret goes at a cell's end, the cell an IME preedit is clipped to, the
//! grid lines, whether the galley's pipes are where the geometry says, and
//! which rows' text is moved to the middle of its cell.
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
    let stroke = egui::Stroke::new(1.0 / painter.pixels_per_point(), color);
    for table in &parts.tables {
        paint_one_table(table, galley, painter, offset, stroke);
    }
}

/// The grid lines of one table, snapped to pixel centres.
#[inline]
fn paint_one_table(
    table: &TableGeometry,
    galley: &egui::Galley,
    painter: &egui::Painter,
    offset: egui::Vec2,
    stroke: egui::Stroke,
) {
    let pixels_per_point = painter.pixels_per_point();
    let snap = |value: f32| ((value * pixels_per_point).floor() + 0.5) / pixels_per_point;
    let Some(rows) = galley
        .rows
        .get(table.galley_row..table.galley_row + table.row_count())
    else {
        return;
    };
    let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
        return;
    };
    let left = first.pos.x;
    let x = |pipe: usize| {
        table
            .pipe_centre(pipe)
            .map(|centre| snap(left + centre + offset.x))
    };
    let (Some(start), Some(end)) = (x(0), x(table.columns)) else {
        return;
    };
    // Snapped as the rules are, so the corners meet at every scale.
    let (top, bottom) = (
        snap(first.min_y() - row_shift(table, galley, 0) + offset.y),
        snap(last.max_y() - row_shift(table, galley, rows.len() - 1) + offset.y),
    );
    for x in (0..=table.columns).filter_map(x) {
        painter.line_segment([egui::pos2(x, top), egui::pos2(x, bottom)], stroke);
    }
    let rules = rows
        .iter()
        .enumerate()
        .filter_map(|(row, placed)| rule_y(table, galley, row, placed))
        .map(|y| snap(y + offset.y));
    let bottom_border = (table.first_row + table.row_count() == table.table_rows).then_some(bottom);
    for y in rules.chain(bottom_border) {
        painter.line_segment([egui::pos2(start, y), egui::pos2(end, y)], stroke);
    }
}

/// The galley y of the horizontal rule slice row `row` starts with, if
/// any: the top border above the header, a rule through the middle of the
/// delimiter row, and a rule above every body row but the first. A centred
/// header with no body rows has no rule under it: the bottom border closes
/// its cell.
fn rule_y(
    table: &TableGeometry,
    galley: &egui::Galley,
    row: usize,
    placed: &egui::epaint::text::PlacedRow,
) -> Option<f32> {
    match table.first_row + row {
        0 => Some(placed.min_y() - row_shift(table, galley, row)),
        1 if table.balanced && table.table_rows == 2 => None,
        1 => Some(f32::midpoint(placed.min_y(), placed.max_y())),
        2 => None,
        _ => Some(placed.min_y()),
    }
}

/// The galley y range slice row `row` of `table` takes in the grid: its
/// placed row's, before `row_shift` moved it.
pub(super) fn band(
    table: &TableGeometry,
    galley: &egui::Galley,
    row: usize,
) -> Option<egui::Rangef> {
    let placed = galley.rows.get(table.galley_row + row)?;
    let shift = row_shift(table, galley, row);
    (row < table.row_count())
        .then(|| egui::Rangef::new(placed.min_y() - shift, placed.max_y() - shift))
}

/// How far slice row `row`'s text is moved down (up when negative) to sit
/// in the middle of its cell, in whole pixels. The hidden delimiter row
/// keeps its height and the rule runs through its middle, so the header
/// cell and the first body cell are each a row and a half tall: their text
/// moves a quarter row towards the rule, or half a row for a header with no
/// body rows, whose cell reaches the bottom border. Zero for every other
/// row, and while the delimiter row's characters are shown.
fn row_shift(table: &TableGeometry, galley: &egui::Galley, row: usize) -> f32 {
    let fraction = match (table.first_row + row, table.table_rows) {
        (0, 2) => 0.5,
        (0, _) => 0.25,
        (2, _) => -0.25,
        _ => return 0.0,
    };
    let height = galley
        .rows
        .get(table.galley_row + row)
        .filter(|_| table.balanced && row < table.row_count())
        .map_or(0.0, |placed| placed.rect().height());
    let pixels_per_point = galley.pixels_per_point;
    (height * fraction * pixels_per_point).round() / pixels_per_point
}

/// Moves the rows `row_shift` names, in a galley just joined from parts.
pub(super) fn balance(parts: &PartedLayout, galley: &mut egui::Galley) {
    for table in &parts.tables {
        for row in [0_usize, 2]
            .into_iter()
            .filter_map(|row| row.checked_sub(table.first_row))
        {
            let shift = row_shift(table, galley, row);
            if let Some(placed) = galley.rows.get_mut(table.galley_row + row) {
                placed.pos.y += shift;
            }
        }
    }
}
