//! The strip that marks the lines differing from the file on disk: 3 points
//! wide at the left edge of the editor's viewport, outside the text, so it
//! stays put when the text scrolls sideways, shows with line numbers off,
//! and takes no width from anything (wrapping and every position are the
//! same with or without it). A run of deleted lines is a small wedge on the
//! boundary where they were, so the state is not told by colour alone.
//!
//! Painted after the editor's background, the gutter and the code band and
//! before the text and the caret, from the rows of the galley being drawn:
//! each row belongs to its line (wrapped rows too, side by side in a table), a row of no height (a
//! grid's hidden line) marks nothing, and consecutive marked rows are one
//! rectangle. Nothing is painted when no runs are shown; otherwise the work
//! is one binary search and one pass over the slice's rows.
use super::painting::{EditorFrame, galley_screen_offset};
use crate::app::domain::buffer::LineRun;
use eframe::egui::{self, emath::GuiRounding as _, epaint::text::PlacedRow};

/// Width of the strip, in points.
const WIDTH: f32 = 3.0;
/// Half the height of a deletion wedge, and its reach to the right.
const WEDGE: f32 = 3.0;

pub(super) fn paint(ui: &egui::Ui, frame: &EditorFrame<'_>) {
    let Some(jobs) = frame.options.line_changes else {
        return;
    };
    let Some((runs, changes)) = jobs
        .changes(frame.buffer)
        .filter(|(runs, _)| !runs.is_empty())
    else {
        return;
    };
    let painter = ui.painter();
    let pixels_per_point = painter.pixels_per_point();
    let left = ui.clip_rect().left().round_to_pixels(pixels_per_point);
    let strip = Strip {
        x: egui::Rangef::new(left, (left + WIDTH).round_to_pixels(pixels_per_point)),
        y: galley_screen_offset(frame.galley, frame.galley_pos).y,
        pixels_per_point,
        color: jobs.color(changes),
        mesh: egui::Mesh::default(),
        open: None,
    };
    let mesh = strip.marks(&frame.galley.rows, frame.first_line, runs);
    painter.add(egui::Shape::mesh(mesh));
}

/// The strip of one frame: its screen x range, the screen y of the galley's
/// top, and the mesh it is drawn as.
struct Strip {
    x: egui::Rangef,
    y: f32,
    pixels_per_point: f32,
    color: egui::Color32,
    mesh: egui::Mesh,
    /// The block of marked rows not drawn yet.
    open: Option<egui::Rangef>,
}

impl Strip {
    /// The marks of `rows` (the first is document line `first_line`) for
    /// `runs` (sorted, disjoint).
    fn marks(mut self, rows: &[PlacedRow], first_line: usize, runs: &[LineRun]) -> egui::Mesh {
        let mut line = first_line;
        let mut leading = true;
        let mut bottom = self.y;
        for row in rows {
            let rect = row.rect();
            let y = egui::Rangef::new(self.y + rect.min.y, self.y + rect.max.y);
            bottom = bottom.max(y.max);
            if leading && deleted_before(runs, line) {
                self.wedge(y.min);
            }
            // A grid's hidden line (no height) neither marks nor breaks a block.
            if rect.height() > 0.0 {
                self.row(y, marked(runs, line));
            }
            leading = row.ends_with_newline;
            line += usize::from(leading);
        }
        self.close();
        if deleted_before(runs, line + 1) {
            self.wedge(bottom);
        }
        self.mesh
    }

    /// A row at `y`: it extends the open block when `marked`, else closes it.
    fn row(&mut self, y: egui::Rangef, marked: bool) {
        if marked {
            self.open = Some(self.open.map_or(y, |open| open.union(y)));
        } else {
            self.close();
        }
    }

    fn close(&mut self) {
        if let Some(open) = self.open.take() {
            let rect = egui::Rect::from_x_y_ranges(self.x, open);
            self.mesh
                .add_colored_rect(rect.round_to_pixels(self.pixels_per_point), self.color);
        }
    }

    /// A wedge pointing into the text at the boundary `y`.
    fn wedge(&mut self, y: f32) {
        let start = self.mesh.vertices.len() as u32;
        for pos in [
            egui::pos2(self.x.min, y - WEDGE),
            egui::pos2(self.x.min + WIDTH + WEDGE, y),
            egui::pos2(self.x.min, y + WEDGE),
        ] {
            self.mesh.colored_vertex(pos, self.color);
        }
        self.mesh.add_triangle(start, start + 1, start + 2);
    }
}

/// Whether a run covers `line`.
fn marked(runs: &[LineRun], line: usize) -> bool {
    let next = runs.partition_point(|run| run.start + run.len <= line);
    runs.get(next).is_some_and(|run| run.start <= line)
}

/// Whether lines were deleted just before `line`.
fn deleted_before(runs: &[LineRun], line: usize) -> bool {
    let next = runs.partition_point(|run| run.start < line);
    runs.get(next)
        .is_some_and(|run| run.start == line && run.len == 0)
}

/// Tells assistive technology, in the editor's description, when the line
/// holding the caret is marked. Only a document with marks shown does any
/// of this, and only while accessibility is on is the caret's line looked up.
pub(super) fn describe_caret_line(
    ui: &egui::Ui,
    editor: &egui::Response,
    buffer: &crate::app::domain::BufferState,
    view: &crate::app::domain::EditorViewState,
    options: super::TextEditOptions<'_>,
) {
    let caret = view.cursor_range.map(|range| range.primary.index);
    let Some((runs, changes)) = options
        .line_changes
        .and_then(|jobs| jobs.changes(buffer))
        .filter(|(runs, _)| !runs.is_empty())
    else {
        return;
    };
    ui.ctx().accesskit_node_builder(editor.id, |node| {
        let tree = buffer.document().piece_tree();
        let line = caret.and_then(|caret| tree.resident_line_index_at_offset(caret));
        if line.is_some_and(|line| marked(runs, line)) {
            node.set_description(changes.caret_line_description());
        }
    });
}
