//! The selection's background in a table line of several rows: each cell is
//! filled as a paragraph of its own is, so a selection never covers text
//! beside it that it does not hold.
use super::layout::{line_pieces, table_left};
use crate::app::domain::{PartedLayout, TallLine};
use eframe::egui;
use std::ops::Range;

/// Pushes to `rects` the galley-local rectangles of the part of `selection`
/// (galley chars) in `line` of `parts`. One that goes on past the line
/// reaches the galley x `right`.
pub(super) fn line_rects(
    parts: &PartedLayout,
    galley: &egui::Galley,
    line: &TallLine,
    selection: &Range<usize>,
    right: f32,
    rects: &mut Vec<egui::Rect>,
) {
    let mut tables = parts.tables.iter();
    let Some((table, row)) = tables.find_map(|table| Some((table, table.row_of_tall(line)?)))
    else {
        return;
    };
    let pieces: Vec<Piece> = line_pieces(table, galley, row)
        .map(|(galley_row, chars)| Piece {
            row: &galley.rows[galley_row],
            chars,
        })
        .collect();
    let (Some(first), Some(last)) = (pieces.first(), pieces.last()) else {
        return;
    };
    let chars = first.chars.start..last.chars.end;
    if selection.end <= chars.start || selection.start > chars.end {
        return;
    }
    let left = table_left(table, galley).unwrap_or_default();
    let goes_on = selection.end > chars.end;
    let pipe = |index| table.line_x(index).map_or(left, |x| left + x);
    let closing = pipe(table.columns);
    let right = right.max(closing);
    if goes_on && selection.start <= chars.start {
        rects.push(egui::Rect::from_x_y_ranges(left..=right, line.y));
        return;
    }
    for (column, cell) in table.row_cells(row).iter().enumerate() {
        let area = egui::Rect::from_x_y_ranges(pipe(column)..=pipe(column + 1), line.y);
        if selection.start < cell.start && selection.end > cell.end {
            rects.push(area);
        } else {
            cell_rects(&pieces, cell, selection, area, rects);
        }
    }
    if goes_on {
        rects.push(egui::Rect::from_x_y_ranges(closing..=right, line.y));
    }
}

struct Piece<'a> {
    row: &'a egui::epaint::text::PlacedRow,
    chars: Range<usize>,
}

impl Piece<'_> {
    /// The rectangle of its chars among `selected`, within `area`: blanks
    /// that hang over a cell's edge are not drawn there.
    fn rect(&self, selected: &Range<usize>, area: egui::Rect) -> Option<egui::Rect> {
        let chars = selected.start.max(self.chars.start)..selected.end.min(self.chars.end);
        if chars.is_empty() {
            return None;
        }
        let edge = |index: usize| {
            let column = egui::text::CharIndex(index - self.chars.start);
            let x = self.row.pos.x + self.row.x_offset(column);
            x.clamp(area.min.x, area.max.x)
        };
        let (from, to) = (edge(chars.start), edge(chars.end));
        let x = from..=to.max(from);
        Some(egui::Rect::from_x_y_ranges(x, self.row.rect().y_range()))
    }
}

/// The rectangles of `selection` in the cell with the chars `cell`, which
/// takes `area`: one for each of its rows, up to the cell's edge where the
/// selection goes on.
fn cell_rects(
    pieces: &[Piece<'_>],
    cell: &Range<usize>,
    selection: &Range<usize>,
    area: egui::Rect,
    rects: &mut Vec<egui::Rect>,
) {
    let selected = selection.start.max(cell.start)..selection.end.min(cell.end);
    let first = rects.len();
    for rect in pieces
        .iter()
        .filter_map(|piece| piece.rect(&selected, area))
    {
        match rects[first..].last_mut() {
            Some(open) if open.min.y == rect.min.y => open.max.x = open.max.x.max(rect.max.x),
            Some(above) => {
                above.max.x = area.max.x;
                rects.push(rect);
            }
            None => rects.push(rect),
        }
    }
    if let Some(top) = rects[first..]
        .first_mut()
        .filter(|_| selection.start < cell.start)
    {
        top.min.x = area.min.x;
    }
    if let Some(last) = rects[first..]
        .last_mut()
        .filter(|_| selection.end > cell.end)
    {
        last.max.x = area.max.x;
    }
}
