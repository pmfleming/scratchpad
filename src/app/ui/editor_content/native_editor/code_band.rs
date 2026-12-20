//! The band under fenced code in Markdown view: the full width of the text
//! area behind every row of a fenced block (its fence lines, its empty lines
//! and the space after its text included), under selection and search
//! highlights and the text.
//!
//! Painted per frame from the galley's rows and the fence states of the
//! slice's lines, which are what its layout styled as code (they are part of
//! the layout's cache key). Nothing runs with Markdown off, and with it on
//! the work is one search of the fence index and, when a line of the slice
//! is fenced, one pass over its rows and its lines' states.
use super::painting::{EditorFrame, galley_screen_offset};
use crate::app::domain::markdown::FenceState;
use eframe::egui;
use std::ops::Range;

pub(super) fn paint(ui: &egui::Ui, frame: &EditorFrame<'_>) {
    let (Some(lines), Some(markdown)) = (frame.markdown_lines.clone(), frame.options.markdown)
    else {
        return;
    };
    let Ok(fences) = markdown.fences.try_borrow() else {
        return;
    };
    let index = fences.index();
    let inside = |state: &FenceState| matches!(state, FenceState::Inside { .. });
    if !index.holds_code(lines.clone())
        || !rows_are_lines(frame.galley, &lines, frame.display_map.is_some())
    {
        return;
    }
    let offset = galley_screen_offset(frame.galley, frame.galley_pos).y;
    let painter = ui.painter();
    let fill = markdown.style.code_background;
    let mut paint = |band: Range<f32>| {
        let y = egui::Rangef::new(band.start + offset, band.end + offset);
        painter.rect_filled(
            egui::Rect::from_x_y_ranges(frame.rect.x_range(), y),
            0.0,
            fill,
        );
    };
    let mut states = index.states(lines);
    let mut state = states.next();
    let mut band: Option<Range<f32>> = None;
    for row in &frame.galley.rows {
        let rect = row.rect();
        match (state.as_ref().is_some_and(inside), band.as_mut()) {
            (true, Some(band)) => band.end = rect.max.y,
            (true, None) => band = Some(rect.min.y..rect.max.y),
            (false, _) => band.take().into_iter().for_each(&mut paint),
        }
        if row.ends_with_newline {
            state = states.next();
        }
    }
    band.into_iter().for_each(paint);
}

/// Whether the galley has one line per document line of `lines`: always,
/// unless a display projection (a replace preview with a line break) added
/// lines, which only `projected` galleys can have.
fn rows_are_lines(galley: &egui::Galley, lines: &Range<usize>, projected: bool) -> bool {
    !projected
        || galley
            .rows
            .iter()
            .filter(|row| row.ends_with_newline)
            .count()
            + 1
            == lines.len()
}
