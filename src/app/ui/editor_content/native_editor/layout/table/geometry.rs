//! What the stored table geometry answers about a joined galley: where the
//! caret goes at a cell's end or in the hidden delimiter row, the cell an
//! IME preedit is clipped to, the grid lines, and whether the galley's
//! pipes are where the geometry says.
use crate::app::domain::{PartedLayout, TableGeometry};
use eframe::egui;

/// Where the caret at `index` is drawn, as its galley row and x, when that
/// is not where the galley puts it: at a cell's end, against the cell's
/// last content glyph (the opening pipe for an empty cell) rather than the
/// closing pipe across the gap; in the hidden delimiter row, at its x in
/// the header row (the first body row when the slice starts below the
/// header), as the row itself has no height. `None` anywhere else.
pub(in crate::app::ui::editor_content::native_editor) fn caret_x(
    parts: &PartedLayout,
    galley: &egui::Galley,
    index: usize,
) -> Option<(usize, f32)> {
    let table = parts.table_of_char(index)?;
    let row = table.row_of_char(index)?;
    if table.hidden_row() == Some(row) {
        let x = galley
            .pos_from_cursor(egui::text::CCursor::new(index))
            .min
            .x;
        return Some((table.galley_row + shown_row(table, row), x));
    }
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

/// The galley-local rectangle of the cell holding a caret at `index` (for
/// the hidden delimiter row, the same column's cell of the row its caret
/// is drawn in).
pub(in crate::app::ui::editor_content::native_editor) fn cell_rect(
    parts: &PartedLayout,
    galley: &egui::Galley,
    index: usize,
) -> Option<egui::Rect> {
    let table = parts.table_of_char(index)?;
    let (row, column) = table.cell_of_char(index)?;
    let placed = galley.rows.get(table.galley_row + shown_row(table, row))?;
    Some(egui::Rect::from_min_max(
        egui::pos2(placed.pos.x + table.pipe_centre(column)?, placed.min_y()),
        egui::pos2(
            placed.pos.x + table.pipe_centre(column + 1)?,
            placed.max_y(),
        ),
    ))
}

/// The slice row a caret in slice row `row` is drawn in: the row itself,
/// or for the hidden delimiter row the header row above it, else the row
/// below.
fn shown_row(table: &TableGeometry, row: usize) -> usize {
    if table.hidden_row() != Some(row) {
        row
    } else if row > 0 {
        row - 1
    } else {
        (row + 1).min(table.row_count().saturating_sub(1))
    }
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
/// outer border, and a rule above every row but the hidden delimiter row
/// (so the one under the header is at the first body row's top), with the
/// rule under the header in a search match's colour while the delimiter
/// row holds one. `offset` is the galley's screen position.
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
    if last.max_y() <= first.min_y() {
        // Only the hidden delimiter row: nothing of the grid to draw.
        return;
    }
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
        snap(first.min_y() + offset.y),
        snap(last.max_y() + offset.y),
    );
    for x in (0..=table.columns).filter_map(x) {
        painter.line_segment([egui::pos2(x, top), egui::pos2(x, bottom)], stroke);
    }
    let hidden = table.hidden_row();
    let rules = rows
        .iter()
        .enumerate()
        .filter(|(row, _)| Some(*row) != hidden)
        .map(|(_, placed)| snap(placed.min_y() + offset.y));
    let bottom_border = (table.first_row + table.row_count() == table.table_rows).then_some(bottom);
    for y in rules.chain(bottom_border) {
        painter.line_segment([egui::pos2(start, y), egui::pos2(end, y)], stroke);
    }
    if let (Some(color), Some(row)) = (table.rule_mark, hidden) {
        let y = rows[row].min_y() + offset.y;
        paint_rule_mark(
            painter,
            y,
            start..=end,
            egui::Stroke::new(2.0 * stroke.width, color),
        );
    }
}

/// The rule under a header in a search match's colour: two physical pixels
/// across screen y `y`, which cover the rule there.
fn paint_rule_mark(
    painter: &egui::Painter,
    y: f32,
    x: std::ops::RangeInclusive<f32>,
    stroke: egui::Stroke,
) {
    let pixels_per_point = painter.pixels_per_point();
    let y = (y * pixels_per_point).round() / pixels_per_point;
    painter.hline(x, y, stroke);
}
