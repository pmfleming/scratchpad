//! A grid table's delimiter row is hidden and has no height (see the table
//! layout), so the caret never rests there where it would be drawn: plain
//! movement continues to the next row that has height, a pointer outside
//! the table rows lands on the row above it, a collapsed caret placed there
//! another way (go to line, undo, find) moves to the header row, and a
//! caret drawn there is drawn on the row above. Its characters are still
//! selected, copied and deleted with a selection across them.
use super::cursor::CursorMovementResult;
use super::layout::hit_test;
use super::types::{CharCursor, CursorRange};
use crate::app::domain::{BufferState, EditorViewState, PartedLayout};
use eframe::egui;
use egui::text::CCursor;

fn has_height(galley: &egui::Galley, row: usize) -> bool {
    galley
        .rows
        .get(row)
        .is_some_and(|placed| placed.rect().height() > 0.0)
}

/// `cursor` moved off a row of no height: to the next row that has height
/// in the direction of travel (`forward`), else in the other direction. A
/// `vertical` move keeps that x; any other goes to the near end of the row
/// (its start going forward, its end going back). `None` when the cursor's
/// row has height.
fn off_hidden_row(
    galley: &egui::Galley,
    parts: Option<&PartedLayout>,
    cursor: CCursor,
    forward: bool,
    vertical: Option<f32>,
) -> Option<CCursor> {
    let row = galley.layout_from_cursor(cursor).row;
    if has_height(galley, row) || galley.rows.is_empty() {
        return None;
    }
    let toward = |forward: bool| {
        if forward {
            (row + 1..galley.rows.len()).find(|row| has_height(galley, *row))
        } else {
            (0..row).rev().find(|row| has_height(galley, *row))
        }
    };
    let (target, forward) = toward(forward)
        .map(|target| (target, forward))
        .or_else(|| toward(!forward).map(|target| (target, !forward)))?;
    let placed = &galley.rows[target];
    if let Some(x) = vertical {
        let pos = egui::vec2(x, placed.rect().center().y);
        let tall = parts.filter(|parts| parts.has_tall_lines());
        let in_cell = tall.and_then(|parts| hit_test(parts, galley, pos));
        return Some(in_cell.map_or_else(|| galley.cursor_from_pos(pos), |hit| hit.cursor()));
    }
    let start: usize = galley.rows[..target]
        .iter()
        .map(|row| usize::from(row.char_count_including_newline()))
        .sum();
    Some(CCursor::new(if forward {
        start
    } else {
        start + usize::from(placed.char_count_excluding_newline())
    }))
}

/// A plain movement's result kept off rows of no height: it continues in
/// the key's direction (Up, Down and the page keys keep the horizontal
/// goal). The galley holds document chars `slice` (a parted layout has no
/// display projection); a result outside them is left as it is.
pub(super) fn keep_moving(
    mut result: CursorMovementResult,
    key: egui::Key,
    galley: &egui::Galley,
    parts: Option<&PartedLayout>,
    slice: std::ops::Range<usize>,
) -> CursorMovementResult {
    let primary = result.cursor.primary;
    if primary.index < slice.start || primary.index > slice.end {
        return result;
    }
    let (char_offset_base, local) = (slice.start, primary.index - slice.start);
    let cursor = CharCursor {
        index: local,
        prefer_next_row: primary.prefer_next_row,
    }
    .to_egui_ccursor();
    let forward = matches!(
        key,
        egui::Key::ArrowRight | egui::Key::ArrowDown | egui::Key::PageDown | egui::Key::End
    );
    let vertical = matches!(
        key,
        egui::Key::ArrowUp | egui::Key::ArrowDown | egui::Key::PageUp | egui::Key::PageDown
    )
    .then(|| {
        result
            .preferred_cursor_x
            .unwrap_or_else(|| galley.pos_from_cursor(cursor).min.x)
    });
    if let Some(moved) = off_hidden_row(galley, parts, cursor, forward, vertical) {
        let moved = CharCursor {
            index: char_offset_base + moved.index.0,
            prefer_next_row: moved.prefer_next_row,
        };
        result.cursor = if result.cursor.is_empty() {
            CursorRange::one(moved)
        } else {
            CursorRange {
                primary: moved,
                secondary: result.cursor.secondary,
            }
        };
    }
    result
}

/// egui's cursor at galley-local `pos`, outside the table rows (which are
/// hit-tested by cell); from a row of no height, the row above it.
pub(super) fn cursor_at(
    galley: &egui::Galley,
    pos: egui::Vec2,
    parts: Option<&PartedLayout>,
) -> CCursor {
    let cursor = galley.cursor_from_pos(pos);
    parts
        .and_then(|_| off_hidden_row(galley, parts, cursor, false, Some(pos.x)))
        .unwrap_or(cursor)
}

/// egui's caret rectangle for `cursor`; on a row of no height, the same x
/// on the row above it (below it at the top), never a caret of no height or
/// one drawn over the next row.
pub(super) fn caret_rect(galley: &egui::Galley, cursor: CCursor) -> egui::Rect {
    let rect = galley.pos_from_cursor(cursor);
    if rect.height() > 0.0 {
        return rect;
    }
    off_hidden_row(galley, None, cursor, false, Some(rect.min.x)).map_or(rect, |moved| {
        let row = galley.layout_from_cursor(moved).row;
        egui::Rect::from_x_y_ranges(rect.x_range(), galley.rows[row].rect().y_range())
    })
}

/// Moves a collapsed caret in the hidden delimiter row of a grid of `parts`
/// to the same place in the header row, as the next table rule would (see
/// `table_input`).
pub(super) fn settle_caret(
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    parts: &PartedLayout,
    char_offset_base: usize,
) {
    let Some(cursor) = view.cursor_range.filter(CursorRange::is_empty) else {
        return;
    };
    let header = cursor
        .primary
        .index
        .checked_sub(char_offset_base)
        .and_then(|local| header_position(parts, local));
    if let Some(local) = header {
        let caret = CharCursor::new(char_offset_base + local);
        view.set_cursor_range_anchored(buffer, CursorRange::one(caret));
    }
}

/// For galley char `local` in a grid's hidden delimiter row, the same
/// place in the header row: the same offset into the same column's cell
/// (at most its end), the first cell's start from before the opening pipe,
/// the last cell's end from past it. `None` elsewhere, or when the slice
/// does not hold the header row.
fn header_position(parts: &PartedLayout, local: usize) -> Option<usize> {
    let table = parts.table_of_char(local)?;
    let row = table
        .hidden_row()
        .filter(|row| *row > 0 && table.row_of_char(local) == Some(*row))?;
    let cells = table.row_cells(row);
    let column = match table.cell_of_char(local) {
        Some((_, column)) => column,
        None if local == *table.row_starts.get(row)? => 0,
        None => cells.len().checked_sub(1)?,
    };
    let header = table.cell(row - 1, column)?;
    let offset = local.saturating_sub(cells.get(column)?.start);
    Some(header.start + offset.min(header.len()))
}
