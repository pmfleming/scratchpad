//! The band under fenced code in Markdown view: the full width of the text
//! area behind every row of a fenced block (its fence lines, its empty lines
//! and the space after its text included), under selection and search
//! highlights and the text.
//!
//! Found from the galley's rows and the fence states of the slice's lines,
//! which are what its layout styled as code (they are part of the layout's
//! cache key), and kept for the galley (`CodeBandRows`). Nothing runs with
//! Markdown off; with it on, a frame searches the fence index once for the
//! runs of fenced lines and, when the slice holds one, paints the kept rows
//! as one mesh of pixel-aligned rectangles (no edge needs feathering).
use super::painting::{EditorFrame, galley_screen_offset};
use eframe::egui::{self, emath::GuiRounding as _};
use std::ops::Range;

pub(super) fn paint(ui: &egui::Ui, frame: &mut EditorFrame<'_>) {
    let (Some(lines), Some(markdown)) = (frame.markdown_lines.clone(), frame.options.markdown)
    else {
        return;
    };
    let Ok(fences) = markdown.fences.try_borrow() else {
        return;
    };
    let index = fences.index();
    if index.code_runs(lines.clone()).next().is_none() {
        return;
    }
    let galley = frame.galley;
    let projected = frame.display_map.is_some();
    let bands = frame.code_band.bands(
        galley,
        lines.start,
        || index.code_runs(lines.clone()),
        |runs, bands| {
            if rows_are_lines(galley, &lines, projected) {
                find_bands(galley, lines.start, runs, bands);
            }
        },
    );
    if bands.is_empty() {
        return;
    }
    let offset = galley_screen_offset(galley, frame.galley_pos).y;
    let painter = ui.painter();
    let (fill, pixels_per_point) = (markdown.style.code_background, painter.pixels_per_point());
    let mut mesh = egui::Mesh::default();
    mesh.reserve_vertices(bands.len() * 4);
    mesh.reserve_triangles(bands.len() * 2);
    for band in bands {
        let y = egui::Rangef::new(band.min + offset, band.max + offset);
        let rect = egui::Rect::from_x_y_ranges(frame.rect.x_range(), y);
        mesh.add_colored_rect(rect.round_to_pixels(pixels_per_point), fill);
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// Pushes to `bands` the galley y range of each block of consecutive rows
/// whose line is in one of `runs` (document lines, in order); the galley's
/// first row is document line `first_line`.
fn find_bands(
    galley: &egui::Galley,
    first_line: usize,
    runs: &[Range<usize>],
    bands: &mut Vec<egui::Rangef>,
) {
    let mut runs = runs.iter();
    let Some(mut run) = runs.next() else {
        return;
    };
    let mut line = first_line;
    let mut band: Option<egui::Rangef> = None;
    for row in &galley.rows {
        let rect = row.rect();
        match (run.contains(&line), band.as_mut()) {
            (true, Some(band)) => band.max = rect.max.y,
            (true, None) => band = Some(rect.y_range()),
            (false, _) => bands.extend(band.take()),
        }
        line += usize::from(row.ends_with_newline);
        if line >= run.end {
            let Some(next) = runs.next() else { break };
            run = next;
        }
    }
    bands.extend(band);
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
