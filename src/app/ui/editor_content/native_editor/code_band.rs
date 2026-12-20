//! The band under fenced code in Markdown view: the full width of the text
//! area behind every row of a fenced block (its fence lines, its empty lines
//! and the space after its text included), under selection and search
//! highlights and the text.
//!
//! Painted per frame from the galley's rows and the fence states of the
//! slice's lines, which are what its layout styled as code (they are part of
//! the layout's cache key). Nothing runs with Markdown off, and with it on
//! the work is one search of the fence index for the runs of fenced lines
//! and, when the slice holds one, one pass over its rows up to the last run.
//! The band is one mesh of pixel-aligned rectangles: no edge needs
//! feathering.
use super::painting::{EditorFrame, galley_screen_offset};
use eframe::egui::{self, emath::GuiRounding as _};
use std::ops::Range;

pub(super) fn paint(ui: &egui::Ui, frame: &EditorFrame<'_>) {
    let (Some(lines), Some(markdown)) = (frame.markdown_lines.clone(), frame.options.markdown)
    else {
        return;
    };
    let Ok(fences) = markdown.fences.try_borrow() else {
        return;
    };
    let mut runs = fences.index().code_runs(lines.clone());
    let Some(mut run) = runs.next() else {
        return;
    };
    if !rows_are_lines(frame.galley, &lines, frame.display_map.is_some()) {
        return;
    }
    let offset = galley_screen_offset(frame.galley, frame.galley_pos).y;
    let painter = ui.painter();
    let (fill, pixels_per_point) = (markdown.style.code_background, painter.pixels_per_point());
    let mut mesh = egui::Mesh::default();
    let mut paint = |band: Range<f32>| {
        let y = egui::Rangef::new(band.start + offset, band.end + offset);
        let rect = egui::Rect::from_x_y_ranges(frame.rect.x_range(), y);
        mesh.add_colored_rect(rect.round_to_pixels(pixels_per_point), fill);
    };
    let mut line = lines.start;
    let mut band: Option<Range<f32>> = None;
    for row in &frame.galley.rows {
        let rect = row.rect();
        match (run.contains(&line), band.as_mut()) {
            (true, Some(band)) => band.end = rect.max.y,
            (true, None) => band = Some(rect.min.y..rect.max.y),
            (false, _) => band.take().into_iter().for_each(&mut paint),
        }
        line += usize::from(row.ends_with_newline);
        if line >= run.end {
            let Some(next) = runs.next() else { break };
            run = next;
        }
    }
    band.into_iter().for_each(paint);
    painter.add(egui::Shape::mesh(mesh));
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
