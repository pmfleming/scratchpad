//! Grid tables in a laid-out slice (Markdown on).
//!
//! A slice that holds grid tables (see `domain::markdown::TableLocator`) is
//! laid out in parts: runs of ordinary text at the pane's wrap width, built
//! exactly as the plain layout would build them, and one part per table
//! with no wrapping, so each table line is one display row by construction,
//! unless its columns are narrowed (see `widths` and `wrapped`).
//! The parts are joined with `Galley::concat` into the editor's one galley.
//! The table's text stays as written and unprojected; only its colours and
//! the gaps before its pipes differ from plain text, and its delimiter row
//! has no height (see `rows`): each other table line is one row of text.
//!
//! With word wrap on, a table wider than the pane is wrapped to it unless told
//! otherwise; without, it keeps its natural width. One still wider than the
//! pane widens the editor's canvas (see `PartedLayout::table_width`) while the
//! text parts keep wrapping at the pane's width.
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
mod estimate;
mod geometry;
mod measure;
mod place;
mod pointer;
mod rows;
mod widths;
mod wrapped;

pub(in crate::app::ui::editor_content::native_editor) use budget::Focus;
#[cfg(test)]
pub(in crate::app::ui::editor_content::native_editor) use budget::{
    COLD_CELLS_PER_FRAME, FORCED_ALLOWANCE, cold_cells_in_frame, estimated_cells_in_frame,
};
pub(in crate::app::ui::editor_content::native_editor) use geometry::{
    caret_x, cell_rect, left as table_left, paint_grid, row_pieces as line_pieces,
};
pub(super) use measure::forget_widths;
pub(in crate::app::ui::editor_content::native_editor) use pointer::{CellHit, hit_test};

use super::super::highlighting::{
    GalleyHighlights, HighlightLayoutStyle, StyledSegments, empty_job, text_part_job,
};
use super::super::types::TextEditOptions;
use crate::app::capacity_metrics;
use crate::app::domain::buffer::PieceTreeLite;
use crate::app::domain::markdown::{GridTable, SliceLines};
use crate::app::domain::{ParagraphGalleys, PartedLayout, TallLine};
use eframe::egui;
use measure::ColumnLayout;
use place::Joined;
use rows::{PartContext, TablePart, hidden_format, hide_line, table_geometry, table_job};
use std::ops::Range;
use std::sync::Arc;
use std::time::Instant;
use wrapped::Parts;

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
    /// Width of the text area, which wrapped tables share.
    pub(super) pane_width: f32,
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
    if parts.has_tall_lines() {
        // Its rows are placed as they come out: laid out again from its text.
        return None;
    }
    let pixels_per_point = ui.ctx().pixels_per_point();
    let galleys: Vec<Arc<egui::Galley>> = ui.fonts_mut(|fonts| {
        parts
            .part_jobs
            .iter()
            .map(|job| fonts.layout_job((**job).clone()))
            .collect()
    });
    let galley = egui::Galley::concat(Arc::clone(&parts.joined_job), &galleys, pixels_per_point);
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
    let style =
        HighlightLayoutStyle::new(ui, options, request.wrap_width, request.highlights.markdown);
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
    let pixels_per_point = ui.ctx().pixels_per_point();
    let pane = widths::Pane {
        width: request.pane_width,
        gutter: options.content_x_offset,
        font_size: style.font_id.size,
        zoom: options.zoom(),
        pixels_per_point,
        word_wrap: options.word_wrap,
    };
    let fences = options
        .markdown
        .and_then(|markdown| markdown.fences.try_borrow().ok());
    let shown = |table: &GridTable, natural| {
        let views = fences.as_ref().map(|fences| fences.views());
        let view = views.and_then(|views| views.get(table.first_line()));
        widths::shown(&natural, view, pane)
    };
    let tables: Vec<(&GridTable, Option<ColumnLayout>)> = request
        .tables
        .iter()
        .map(AsRef::as_ref)
        .zip(planned.columns)
        .map(|(table, columns)| (table, columns.map(|columns| shown(table, columns))))
        .filter(|(_, columns)| !pushes_text_off(&neighbours, columns.as_ref()))
        .collect();
    if tables.is_empty() {
        return Built::Plain;
    }
    let may_grow = tables.iter().any(|(table, columns)| {
        let views = fences.as_ref().map(|fences| fences.views());
        let changed = views.is_some_and(|views| views.get(table.first_line()).is_some());
        columns.is_none() && (options.word_wrap || changed)
    });
    let segments = StyledSegments::new(request.text, request.highlights.clone());
    let context = PartContext {
        ui,
        text: request.text,
        segments: &segments,
        search: request.highlights.search,
        style: &style,
        pixels_per_point,
    };
    let mut joined = neighbours;
    joined.wrap.max_width = request.wrap_width;
    join_parts(
        &context,
        paragraphs,
        SliceTables {
            first_line: request.first_line,
            lines: &lines,
            tables: &tables,
            may_grow,
            row_keys: planned.row_keys,
        },
        joined,
    )
}

/// The tables of a slice, with the columns each is shown with.
struct SliceTables<'a> {
    /// Document line of the slice's first line.
    first_line: usize,
    lines: &'a LineStarts,
    tables: &'a [(&'a GridTable, Option<ColumnLayout>)],
    may_grow: bool,
    row_keys: Vec<u64>,
}

/// Lays out the parts and joins them into a galley of the job `joined`, which
/// is still empty.
fn join_parts(
    context: &PartContext<'_>,
    paragraphs: &mut ParagraphGalleys,
    slice: SliceTables<'_>,
    mut joined: egui::text::LayoutJob,
) -> Built {
    let (tables, pixels_per_point) = (slice.tables, context.pixels_per_point);
    let mut slice_parts = Parts::default();
    let table_geometry = add_parts(
        context,
        slice.lines,
        (slice.first_line, tables),
        &mut slice_parts,
        paragraphs,
    );
    let ctx = context.ui.ctx();
    let laid_out = std::mem::take(&mut slice_parts.galleys);
    let galleys: Vec<Arc<egui::Galley>> = laid_out
        .into_iter()
        .zip(&slice_parts.jobs)
        .map(|(galley, job)| galley.unwrap_or_else(|| paragraphs.layout(ctx, Arc::clone(job))))
        .collect();
    let style = context.style;
    joined.append(
        context.text,
        0.0,
        style.format(style.text_color, egui::Color32::TRANSPARENT),
    );
    let joined_job = Arc::new(joined);
    let left = |part: usize| part_left(&table_geometry, part, &joined_job, pixels_per_point);
    let joined = Joined::new(
        Arc::clone(&joined_job),
        &galleys,
        &slice_parts,
        left,
        pixels_per_point,
    );
    let geometry = joined.tables(table_geometry);
    let tall_lines = joined.tall_lines(&geometry);
    let hidden_rows = hidden_rows(&slice, &joined.galley, &tall_lines);
    let parts = PartedLayout {
        // Not kept for a layout `revalidate` cannot use them for.
        part_jobs: if tall_lines.is_empty() {
            slice_parts.jobs
        } else {
            Vec::new()
        },
        joined_job,
        tall_lines,
        may_grow: slice.may_grow,
        tables: geometry,
        deferred: tables
            .iter()
            .filter(|(_, columns)| columns.is_none())
            .count(),
        row_keys: slice.row_keys,
        hidden_rows,
    };
    if geometry::aligned(&parts, &joined.galley, pixels_per_point) {
        Built::Parted(Arc::new(joined.galley), parts)
    } else {
        Built::Misaligned
    }
}

/// The scroll rows of the delimiter rows of the slice's tables, in order.
fn hidden_rows(slice: &SliceTables<'_>, galley: &egui::Galley, tall: &[TallLine]) -> Vec<usize> {
    let lines = slice.first_line..slice.first_line + slice.lines.count();
    let hidden = slice.tables.iter().map(|(table, _)| table.first_line() + 1);
    let mut hidden = hidden.filter(|line| lines.contains(line)).peekable();
    let mut rows = Vec::new();
    let mut line = slice.first_line;
    for (index, row) in galley.rows.iter().enumerate() {
        if hidden.next_if_eq(&line).is_some() {
            let above = tall.iter().take_while(|tall| tall.rows.end <= index);
            let pieces: usize = above.map(|tall| tall.rows.len() - 1).sum();
            rows.push(index - pieces);
        }
        if hidden.peek().is_none() {
            break;
        }
        line += usize::from(row.ends_with_newline);
    }
    rows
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

/// Galley x of the left edge of the table that part `part` belongs to: under
/// right-to-left reading order the table ends at x = 0.
fn part_left(
    tables: &[PartTable],
    part: usize,
    joined: &egui::text::LayoutJob,
    pixels_per_point: f32,
) -> f32 {
    if joined.halign != egui::Align::RIGHT {
        return 0.0;
    }
    let after = tables.partition_point(|(parts, _)| parts.end <= part);
    let width = tables.get(after).map_or(0.0, |(_, table)| table.width());
    -(width * pixels_per_point).round() / pixels_per_point
}

/// A table's parts and its geometry.
type PartTable = (Range<usize>, crate::app::domain::TableGeometry);

/// Adds the parts, in order, and returns each grid's geometry. A table with
/// no column layout (deferred) is a part of plain source that never wraps,
/// its delimiter row hidden. The line break between two parts belongs to
/// neither.
fn add_parts(
    context: &PartContext<'_>,
    lines: &LineStarts,
    (first_line, tables): (usize, &[(&GridTable, Option<ColumnLayout>)]),
    parts: &mut Parts,
    paragraphs: &mut ParagraphGalleys,
) -> Vec<PartTable> {
    let mut geometry = Vec::with_capacity(tables.len());
    let mut next_line = 0;
    for (table, columns) in tables {
        let rows = slice_rows(table, first_line, lines.count());
        if rows.is_empty() {
            continue;
        }
        if rows.start > next_line {
            parts.push(text_job(context, lines, next_line..rows.start));
        }
        next_line = rows.end;
        let Some(columns) = columns else {
            let mut job = text_job(context, lines, rows.clone());
            job.wrap.max_width = f32::INFINITY;
            let delimiter = (table.first_line() + 1).checked_sub(first_line);
            if let Some(line) = delimiter.filter(|line| rows.contains(line)) {
                hide_line(&mut job, line - rows.start, &hidden_format(context.style));
            }
            parts.push(job);
            continue;
        };
        let first_row = rows.start + first_line - table.first_line();
        let part = TablePart {
            table,
            columns,
            first_row,
            row_chars: rows.map(|line| lines.char_start(line)).collect(),
        };
        let first_part = parts.jobs.len();
        let table = if columns.narrowed {
            let cells = wrapped::table_parts(context, &part, parts, paragraphs);
            table_geometry(context, &part, cells)
        } else {
            let (job, table) = table_job(context, &part);
            parts.push(job);
            table
        };
        geometry.push((first_part..parts.jobs.len(), table));
    }
    if next_line < lines.count() {
        parts.push(text_job(context, lines, next_line..lines.count()));
    }
    geometry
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
