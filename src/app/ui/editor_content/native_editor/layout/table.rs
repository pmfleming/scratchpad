//! Grid tables in a laid-out slice (Markdown on).
//!
//! A slice that holds grid tables (see `domain::markdown::TableLocator`) is
//! laid out in parts: runs of ordinary text at the pane's wrap width, built
//! exactly as the plain layout would build them, and one part per table
//! with no wrapping, so each table line is one display row by construction.
//! The parts are joined with `Galley::concat` into the editor's one galley.
//! The table's text stays as written and unprojected; only its colours and
//! the gaps before its pipes differ from plain text, and its delimiter row
//! has no height (see `rows`): each other table line is one row of text.
//!
//! A table keeps its natural width: with word wrap on, one wider than the
//! pane widens the editor's canvas (see `PartedLayout::table_width`) while
//! the text parts keep wrapping at the pane's width.
//!
//! A slice with no grid table takes the plain
//! layout path unchanged. So does every slice with Markdown off, a display
//! projection (visible control characters, a replace preview), a long-line
//! window.
//!
//! Under right-to-left reading order the parts are right-aligned like the
//! plain layout's rows, a table as a block: its columns keep their order.
//! With word wrap on, a table wider than the wrap width stays plain text
//! (see `pushes_text_off`).
//!
//! A table whose first layout does not fit the frame's budget (see
//! `budget`) is drawn as plain source, unwrapped and with its delimiter row
//! hidden as the grid hides it, for that frame; the layout is then
//! provisional (`PartedLayout::deferred`), is not cached, and
//! asks for another frame, which lays it out again.
mod budget;
mod geometry;
mod measure;
mod pointer;
mod rows;

pub(in crate::app::ui::editor_content::native_editor) use budget::Focus;
#[cfg(test)]
pub(in crate::app::ui::editor_content::native_editor) use budget::{
    COLD_CELLS_PER_FRAME, FORCED_ALLOWANCE, cold_cells_in_frame,
};
pub(in crate::app::ui::editor_content::native_editor) use geometry::{
    caret_x, cell_rect, paint_grid,
};
pub(super) use measure::forget_widths;
pub(in crate::app::ui::editor_content::native_editor) use pointer::hit_test;

use super::super::highlighting::{
    GalleyHighlights, HighlightLayoutStyle, StyledSegments, empty_job, text_part_job,
};
use super::super::types::TextEditOptions;
use crate::app::capacity_metrics;
use crate::app::domain::buffer::PieceTreeLite;
use crate::app::domain::markdown::{GridTable, SliceLines};
use crate::app::domain::{ParagraphGalleys, PartedLayout};
use eframe::egui;
use measure::ColumnLayout;
use rows::{PartContext, TablePart, hidden_format, hide_line, table_job};
use std::ops::Range;
use std::sync::Arc;
use std::time::Instant;

/// The grid tables of a slice of whole lines starting at document line
/// `first_line`, or none when `eligible` is false or Markdown is off.
pub(super) fn grid_tables(
    options: TextEditOptions<'_>,
    tree: &PieceTreeLite,
    text: &str,
    first_line: usize,
    eligible: bool,
) -> Vec<Arc<GridTable>> {
    let Some(markdown) = options.markdown.filter(|_| eligible) else {
        return Vec::new();
    };
    let Ok(mut fences) = markdown.fences.try_borrow_mut() else {
        return Vec::new();
    };
    fences.grid_tables(tree, SliceLines { text, first_line })
}

/// A slice to lay out in parts.
pub(super) struct PartedRequest<'a> {
    /// The slice's text: whole lines, the last without its line break.
    pub(super) text: &'a str,
    /// Document line of the slice's first line.
    pub(super) first_line: usize,
    pub(super) highlights: GalleyHighlights<'a>,
    pub(super) wrap_width: f32,
    pub(super) tables: &'a [Arc<GridTable>],
    /// Where the user is looking: the tables nearest it are laid out first.
    pub(super) focus: &'a Focus,
    pub(super) tree: &'a PieceTreeLite,
    /// The view's last layout (its grid rows are laid out already).
    pub(super) drawn: Option<&'a PartedLayout>,
}

enum Built {
    Parted(Arc<egui::Galley>, PartedLayout),
    /// The galley's pipes are not where the measured widths put them.
    Misaligned,
    /// Every grid table of the slice stays plain text (see
    /// `pushes_text_off`).
    Plain,
}

/// Lays the slice out in parts. `None` when it holds no grid table, when
/// every one stays plain text, or when the columns do not line up even with
/// freshly measured widths; the caller then lays the slice out as plain
/// text.
pub(super) fn build(
    ui: &egui::Ui,
    options: TextEditOptions<'_>,
    request: &PartedRequest<'_>,
    paragraphs: &mut ParagraphGalleys,
) -> Option<(Arc<egui::Galley>, PartedLayout)> {
    if request.tables.is_empty() {
        return None;
    }
    let started_at = Instant::now();
    let built = match build_once(ui, options, request, paragraphs) {
        Built::Misaligned => {
            measure::forget_widths();
            build_once(ui, options, request, paragraphs)
        }
        built @ (Built::Parted(..) | Built::Plain) => built,
    };
    capacity_metrics::record_layout_job(request.text.len(), started_at.elapsed());
    match built {
        Built::Parted(galley, parts) => Some((galley, parts)),
        Built::Misaligned | Built::Plain => None,
    }
}

/// A cache hit after egui's fonts changed: lays every part out again with
/// the current fonts and joins them again. `None` if the columns no longer
/// line up (the fonts changed): lay the slice out again.
pub(super) fn revalidate(ui: &egui::Ui, parts: &PartedLayout) -> Option<Arc<egui::Galley>> {
    let pixels_per_point = ui.ctx().pixels_per_point();
    let galleys: Vec<Arc<egui::Galley>> = ui.fonts_mut(|fonts| {
        parts
            .part_jobs
            .iter()
            .map(|job| fonts.layout_job((**job).clone()))
            .collect()
    });
    let galley = join_parts(parts, &galleys, pixels_per_point);
    if geometry::aligned(parts, &galley, pixels_per_point) {
        Some(Arc::new(galley))
    } else {
        measure::forget_widths();
        None
    }
}

fn build_once(
    ui: &egui::Ui,
    options: TextEditOptions<'_>,
    request: &PartedRequest<'_>,
    paragraphs: &mut ParagraphGalleys,
) -> Built {
    let style = HighlightLayoutStyle::new(ui, options, request.wrap_width);
    let lines = LineStarts::new(request.text);
    let plan = budget::Plan {
        tables: request.tables,
        first_line: request.first_line,
        line_count: lines.count(),
        focus: request.focus,
        tree: request.tree,
        drawn: request.drawn,
    };
    let planned = budget::plan(ui, style.font_id, &plan);
    let neighbours = empty_job(&style);
    let tables: Vec<(&GridTable, Option<ColumnLayout>)> = request
        .tables
        .iter()
        .map(AsRef::as_ref)
        .zip(planned.columns)
        .filter(|(_, columns)| !pushes_text_off(&neighbours, columns.as_ref()))
        .collect();
    if tables.is_empty() {
        return Built::Plain;
    }
    let pixels_per_point = ui.ctx().pixels_per_point();
    let segments = StyledSegments::new(request.text, request.highlights.clone());
    let context = PartContext {
        ui,
        text: request.text,
        segments: &segments,
        search: request.highlights.search,
        style: &style,
        pixels_per_point,
    };
    let (part_jobs, table_geometry) = part_jobs(&context, &lines, request.first_line, &tables);
    let galleys: Vec<Arc<egui::Galley>> = part_jobs
        .iter()
        .map(|job| paragraphs.layout(ui.ctx(), (**job).clone()))
        .collect();
    let mut joined = neighbours;
    joined.append(
        request.text,
        0.0,
        style.format(style.text_color, egui::Color32::TRANSPARENT),
    );
    joined.wrap.max_width = request.wrap_width;
    let joined_job = Arc::new(joined);
    let parts = PartedLayout {
        part_jobs,
        joined_job,
        tables: place_tables(table_geometry, &galleys),
        deferred: tables
            .iter()
            .filter(|(_, columns)| columns.is_none())
            .count(),
        row_keys: planned.row_keys,
    };
    let galley = join_parts(&parts, &galleys, pixels_per_point);
    if geometry::aligned(&parts, &galley, pixels_per_point) {
        Built::Parted(Arc::new(galley), parts)
    } else {
        Built::Misaligned
    }
}

/// The galleys of the parts joined into the slice's galley, the height of
/// each table's hidden delimiter row left as blank space under the table:
/// every row after it is where plain text puts it. The rows are the joined
/// galley's own: the parts' galleys (which may be shared and kept) are not
/// changed.
pub(in crate::app::ui::editor_content::native_editor) fn join_parts(
    parts: &PartedLayout,
    galleys: &[Arc<egui::Galley>],
    pixels_per_point: f32,
) -> egui::Galley {
    let mut galley = egui::Galley::concat(Arc::clone(&parts.joined_job), galleys, pixels_per_point);
    let mut first = 0;
    let mut blank = 0.0;
    for part in galleys {
        let rows = first..first + part.rows.len();
        for row in &mut galley.rows[rows.clone()] {
            row.pos.y += blank;
        }
        if part.rows.iter().any(|row| row.rect().height() <= 0.0) {
            blank += part
                .rows
                .iter()
                .map(|row| row.rect().height())
                .fold(0.0, f32::max);
        }
        first = rows.end;
    }
    galley.rect.max.y += blank;
    galley.mesh_bounds.max.y += blank;
    galley
}

/// Whether a table with `columns` stays plain text beside parts laid out
/// as `neighbours`: right-aligned text wrapped narrower than the table.
/// Its rows would line up with the table's right edge, off the pane at
/// first, so a right-to-left table wider than the wrap width is not drawn
/// as a grid. Final, like any plain text: nothing asks for another frame.
fn pushes_text_off(neighbours: &egui::text::LayoutJob, columns: Option<&ColumnLayout>) -> bool {
    neighbours.halign == egui::Align::RIGHT
        && columns.is_some_and(|columns| columns.width() > neighbours.wrap.max_width)
}

/// A table's geometry and the index of its part.
type PartTable = (usize, crate::app::domain::TableGeometry);

/// The jobs of the parts, in order, and each grid's geometry. A table with
/// no column layout (deferred) is a part of plain source that never wraps,
/// its delimiter row hidden.
/// The line break between two parts belongs to neither.
fn part_jobs(
    context: &PartContext<'_>,
    lines: &LineStarts,
    first_line: usize,
    tables: &[(&GridTable, Option<ColumnLayout>)],
) -> (Vec<Arc<egui::text::LayoutJob>>, Vec<PartTable>) {
    let mut jobs = Vec::with_capacity(tables.len() * 2 + 1);
    let mut geometry = Vec::with_capacity(tables.len());
    let mut next_line = 0;
    for (table, columns) in tables {
        let rows = slice_rows(table, first_line, lines.count());
        if rows.is_empty() {
            continue;
        }
        if rows.start > next_line {
            jobs.push(Arc::new(text_job(context, lines, next_line..rows.start)));
        }
        next_line = rows.end;
        let Some(columns) = columns else {
            let mut job = text_job(context, lines, rows.clone());
            job.wrap.max_width = f32::INFINITY;
            let delimiter = (table.first_line() + 1).checked_sub(first_line);
            if let Some(line) = delimiter.filter(|line| rows.contains(line)) {
                hide_line(&mut job, line - rows.start, &hidden_format(context.style));
            }
            jobs.push(Arc::new(job));
            continue;
        };
        let first_row = rows.start + first_line - table.first_line();
        let part = TablePart {
            table,
            columns,
            first_row,
            row_chars: rows.map(|line| lines.char_start(line)).collect(),
        };
        let (job, table_geometry) = table_job(context, &part);
        geometry.push((jobs.len(), table_geometry));
        jobs.push(Arc::new(job));
    }
    if next_line < lines.count() {
        jobs.push(Arc::new(text_job(context, lines, next_line..lines.count())));
    }
    (jobs, geometry)
}

/// The slice lines (indices from 0) holding rows of `table`.
fn slice_rows(table: &GridTable, first_line: usize, line_count: usize) -> Range<usize> {
    let lines = table.lines();
    let start = lines.start.saturating_sub(first_line).min(line_count);
    let end = lines.end.saturating_sub(first_line).min(line_count);
    start..end
}

fn text_job(
    context: &PartContext<'_>,
    lines: &LineStarts,
    slice_lines: Range<usize>,
) -> egui::text::LayoutJob {
    let chars = lines.char_start(slice_lines.start)..lines.char_end(slice_lines.end - 1);
    text_part_job(context.text, context.segments, chars, context.style)
}

/// Sets each table's first galley row from the rows of the parts before it.
fn place_tables(
    tables: Vec<PartTable>,
    galleys: &[Arc<egui::Galley>],
) -> Vec<crate::app::domain::TableGeometry> {
    let mut first_rows = Vec::with_capacity(galleys.len());
    let mut rows = 0;
    for galley in galleys {
        first_rows.push(rows);
        rows += galley.rows.len();
    }
    tables
        .into_iter()
        .map(|(part, mut table)| {
            table.galley_row = first_rows.get(part).copied().unwrap_or_default();
            table
        })
        .collect()
}

/// The char offset where each line of the slice starts.
struct LineStarts {
    starts: Vec<usize>,
    chars: usize,
}

impl LineStarts {
    fn new(text: &str) -> Self {
        let mut starts = vec![0];
        let mut chars = 0;
        for line in text.split('\n') {
            chars += if line.is_ascii() {
                line.len()
            } else {
                line.chars().count()
            };
            chars += 1;
            starts.push(chars);
        }
        starts.pop();
        Self {
            starts,
            chars: chars.saturating_sub(1),
        }
    }

    fn count(&self) -> usize {
        self.starts.len()
    }

    fn char_start(&self, line: usize) -> usize {
        self.starts.get(line).copied().unwrap_or(self.chars)
    }

    /// Where line `line` ends, before its line break.
    fn char_end(&self, line: usize) -> usize {
        self.starts
            .get(line + 1)
            .map_or(self.chars, |next| next.saturating_sub(1))
    }
}
