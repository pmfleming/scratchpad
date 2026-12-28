//! The parts of a grid table with columns narrower than their text.
//!
//! A line whose cells all fit stays a row of the ordinary table job (see
//! `rows`). A line with a cell that needs more rows is laid out in pieces,
//! each a galley of its own, in the order of the text: cells next to one
//! another that fit are one piece, as in a row; for a cell that does not, the
//! pipe with the padding after it, the cell's text wrapped at the column's
//! width, and the padding after the text; then the closing pipe. The pieces
//! are placed side by side ([`super::place`]), so the joined galley still
//! holds every char of the text once, in order: carets, selections, search
//! marks and copying work on it as on any galley.
//!
//! Padding never wraps, or the blanks that line a table's source up would
//! make empty rows: what does not fit its column is drawn closer together.
use super::measure::{COLUMN_SLACK_PT, ColumnLayout, text_width};
use super::place::Place;
use super::rows::{Gap, PartContext, Role, RowEmitter, TablePart, row_role};
use crate::app::domain::ParagraphGalleys;
use crate::app::domain::markdown::{GridRow, MAX_TABLE_COLUMNS};
use eframe::egui;
use egui::text::LayoutJob;
use std::ops::Range;
use std::sync::Arc;

/// The parts of a slice, in the order of its text.
#[derive(Default)]
pub(super) struct Parts {
    pub(super) jobs: Vec<Arc<LayoutJob>>,
    /// The galleys laid out already, by job.
    pub(super) galleys: Vec<Option<Arc<egui::Galley>>>,
    /// Where each part goes.
    pub(super) places: Vec<Place>,
}

impl Parts {
    /// A part below the ones before it.
    pub(super) fn push(&mut self, job: LayoutJob) {
        self.jobs.push(Arc::new(job));
        self.galleys.push(None);
        self.places.push(Place::Below);
    }

    fn push_piece(&mut self, job: LayoutJob, galley: Arc<egui::Galley>, place: Place) {
        self.jobs.push(Arc::new(job));
        self.galleys.push(Some(galley));
        self.places.push(place);
    }
}

/// A cell's chars in the slice: all of them, and its text without padding.
struct CellChars {
    all: Range<usize>,
    text: Range<usize>,
}

impl CellChars {
    fn of(row: &GridRow, line_char: usize, column: usize) -> Self {
        let chars = &row.cells()[column].chars;
        let all = line_char + chars.start..line_char + chars.end;
        let text = row.cell_text(column).unwrap_or_default();
        let blank = |ch: char| ch == ' ' || ch == '\t';
        // Blanks are one byte each.
        let leading = text.len() - text.trim_start_matches(blank).len();
        let trailing = text.len() - text.trim_end_matches(blank).len();
        let start = all.start + leading;
        let end = all.end.saturating_sub(trailing).max(start);
        Self {
            all,
            text: start..end,
        }
    }
}

/// Pushes the parts of `part`, a table with narrowed columns, and returns the
/// cells' chars.
pub(super) fn table_parts(
    context: &PartContext<'_>,
    part: &TablePart<'_>,
    parts: &mut Parts,
    paragraphs: &mut ParagraphGalleys,
) -> Vec<Range<usize>> {
    let rows: Vec<(usize, &GridRow, usize)> = part
        .row_chars
        .iter()
        .enumerate()
        .filter_map(|(offset, &line_char)| {
            let index = part.first_row + offset;
            Some((index, part.table.rows().get(index)?, line_char))
        })
        .collect();
    let tall: Vec<TallCells> = rows
        .iter()
        .map(|(index, row, _)| match row_role(*index) {
            Role::Hidden => TallCells::default(),
            _ => TallCells::of(context, part.columns, row),
        })
        .collect();
    let mut emitter = RowEmitter::new(context, part);
    for (at, &(index, row, line_char)) in rows.iter().enumerate() {
        if tall[at].any() {
            let mut line = Line {
                emitter: &mut emitter,
                parts,
                paragraphs,
                role: row_role(index),
            };
            line.lay_out(row, line_char, tall[at]);
            continue;
        }
        let run_goes_on = tall.get(at + 1).is_some_and(|next| !next.any());
        emitter.row(row, row_role(index), line_char, run_goes_on);
        if !run_goes_on {
            parts.push(emitter.take_job());
        }
    }
    emitter.cells
}

/// Whether the cell of `row` in `column` fits it on one row.
fn fits(context: &PartContext<'_>, columns: &ColumnLayout, row: &GridRow, column: usize) -> bool {
    let width = |text: &str| {
        text_width(
            context.ui,
            text,
            context.style.font_id,
            context.pixels_per_point,
        )
    };
    let text = row.cell_text(column).unwrap_or_default();
    // Without the blanks at its end, which are measured alone: the rest is
    // another text to shape.
    let blanks = &text[text.trim_end_matches([' ', '\t']).len()..];
    let over = width(text) - columns.room(column) - 0.01;
    over <= 0.0 || !blanks.is_empty() && over <= width(blanks)
}

/// The cells of a line that need more than one row, a bit each.
#[derive(Clone, Copy, Default)]
struct TallCells(u128);

const _: () = assert!(MAX_TABLE_COLUMNS <= u128::BITS as usize);

impl TallCells {
    fn of(context: &PartContext<'_>, columns: &ColumnLayout, row: &GridRow) -> Self {
        let tall = (0..row.cells().len()).filter(|&column| !fits(context, columns, row, column));
        Self(tall.fold(0, |cells, column| cells | 1 << column))
    }

    fn any(self) -> bool {
        self.0 != 0
    }

    fn has(self, column: usize) -> bool {
        self.0 >> column & 1 != 0
    }
}

/// One line of a table laid out in pieces.
struct Line<'a, 'c> {
    emitter: &'a mut RowEmitter<'c>,
    parts: &'a mut Parts,
    paragraphs: &'a mut ParagraphGalleys,
    role: Role,
}

impl Line<'_, '_> {
    fn lay_out(&mut self, row: &GridRow, line_char: usize, tall: TallCells) {
        let columns = self.emitter.columns;
        let count = row.cells().len();
        let mut fitting = 0..0;
        for (column, x) in (0..count).zip(columns.pipe_x.iter().copied()) {
            let cell = CellChars::of(row, line_char, column);
            if tall.has(column) {
                self.fitting(row, line_char, fitting, false);
                fitting = column + 1..column + 1;
                self.cell(&cell, x, columns.room(column));
            } else {
                fitting.end = column + 1;
            }
            self.emitter.cells.push(cell.all);
        }
        self.fitting(row, line_char, fitting, true);
    }

    /// The cells of `columns`, each on one row, as one piece; the closing
    /// pipe with them (or alone) when they are the `last` of the line.
    fn fitting(&mut self, row: &GridRow, line_char: usize, columns: Range<usize>, last: bool) {
        if columns.is_empty() && !last {
            return;
        }
        let emitter = &mut *self.emitter;
        let pipe_x = &emitter.columns.pipe_x;
        let first = if columns.is_empty() {
            row.cells().len()
        } else {
            columns.start
        };
        let at = pipe_x.get(first).copied().unwrap_or_default();
        let mut x = at;
        for column in columns.clone() {
            let chars = &row.cells()[column].chars;
            let chars = line_char + chars.start..line_char + chars.end;
            let pipe = chars.start - 1..chars.start;
            x = emitter.pipe_at(pipe, column, Role::Pipe, x);
            x = emitter.cell(chars, column, self.role, x);
        }
        if last {
            let closing = line_char + row.cells().last().map_or(0, |cell| cell.chars.end);
            let end = line_char + row.char_len() + usize::from(row.crlf());
            emitter.pipe_at(closing..end, row.cells().len(), Role::Pipe, x);
        }
        self.piece(egui::vec2(at, 0.0), f32::INFINITY, last);
    }

    /// The pieces of `cell`, its pipe at `x` and `room` wide.
    fn cell(&mut self, cell: &CellChars, x: f32, room: f32) {
        let emitter = &mut *self.emitter;
        let pipe_width = emitter.columns.pipe_width;
        let leading = cell.all.start..cell.text.start;
        let padding = emitter.width(&leading);
        let shown = if cell.text.is_empty() {
            padding.min(room)
        } else {
            emitter.narrow_padding(room).min(padding)
        };
        let pipe = cell.all.start - 1..cell.all.start;
        emitter.push(pipe, Gap::default(), Role::Pipe, false);
        emitter.squeezed(leading, (padding, shown), self.role);
        self.piece(egui::vec2(x, 0.0), f32::INFINITY, false);
        let mut end = egui::vec2(x + pipe_width + shown, 0.0);
        if !cell.text.is_empty() {
            self.emitter
                .push(cell.text.clone(), Gap::default(), self.role, false);
            // Rounded down: egui rounds the width it wraps at.
            let width = (room - shown + 0.01).floor().max(1.0);
            let galley = self.piece(end, width, false);
            if let Some(last) = galley.rows.last() {
                end += egui::vec2(last.rect().right(), last.min_y());
            }
        }
        let trailing = cell.text.end..cell.all.end;
        if !trailing.is_empty() {
            let natural = self.emitter.width(&trailing);
            let right = x + pipe_width + room + COLUMN_SLACK_PT;
            let shown = natural.min((right - end.x).max(0.0));
            self.emitter.squeezed(trailing, (natural, shown), self.role);
            self.piece(end, f32::INFINITY, false);
        }
    }

    /// Ends the piece the emitter holds: laid out at `width`, `at` from the
    /// line's top left corner.
    fn piece(&mut self, at: egui::Vec2, width: f32, ends_line: bool) -> Arc<egui::Galley> {
        let mut job = self.emitter.take_job();
        job.halign = egui::Align::LEFT;
        job.wrap.max_width = width;
        let ctx = self.emitter.context.ui.ctx();
        let galley = self.paragraphs.layout_line(ctx, &job);
        let place = Place::InLine { at, ends_line };
        self.parts.push_piece(job, Arc::clone(&galley), place);
        galley
    }
}
