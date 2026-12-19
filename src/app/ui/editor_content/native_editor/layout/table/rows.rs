//! The job of one grid table part: its rows in the slice, never wrapped and
//! aligned as the text around it, the pipes and the delimiter row
//! transparent, the columns aligned with `leading_space`.
//!
//! Sections are pushed one per highlight piece, never merged (merging a pipe
//! into a neighbour of the same format would shape across it). The gap
//! before each closing pipe is computed from the widths of the pieces this
//! row actually emits, so a highlight that splits a cell (and loses a
//! kerning pair) cannot move a column.
use super::super::super::highlighting::{
    HighlightKind, HighlightLayoutStyle, StyledSegments, empty_job,
};
use super::measure::{ColumnLayout, text_width};
use crate::app::domain::TableGeometry;
use crate::app::domain::markdown::{GridRow, GridTable};
use eframe::egui;
use egui::text::{ByteIndex, LayoutJob, LayoutSection};
use std::ops::Range;

/// What the pieces of a table are drawn as.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    /// A pipe, with the line ending after a closing pipe: shown only when
    /// highlighted, so a selection still shows the source characters.
    Pipe,
    /// A delimiter-row cell: hidden like a pipe, but it takes its width.
    Rule,
    /// A header cell: the heading colour.
    Header,
    Body,
}

/// The slice and how it is styled, shared by every part.
pub(super) struct PartContext<'a> {
    pub(super) ui: &'a egui::Ui,
    pub(super) text: &'a str,
    pub(super) segments: &'a StyledSegments,
    pub(super) style: &'a HighlightLayoutStyle<'a>,
    pub(super) pixels_per_point: f32,
}

/// The rows of one table that a slice holds.
pub(super) struct TablePart<'a> {
    pub(super) table: &'a GridTable,
    pub(super) columns: &'a ColumnLayout,
    /// Index of the first of those rows in the table.
    pub(super) first_row: usize,
    /// Slice char index where each of those rows starts.
    pub(super) row_chars: Vec<usize>,
}

/// The job of `part` and its geometry (without its galley row, which is
/// known once every part is laid out).
pub(super) fn table_job(
    context: &PartContext<'_>,
    part: &TablePart<'_>,
) -> (LayoutJob, TableGeometry) {
    let mut emitter = RowEmitter {
        context,
        columns: part.columns,
        job: empty_job(context.style),
        cells: Vec::with_capacity(part.row_chars.len() * part.table.columns()),
    };
    emitter.job.wrap.max_width = f32::INFINITY;
    let last = part.row_chars.len().saturating_sub(1);
    for (offset, &line_char) in part.row_chars.iter().enumerate() {
        let index = part.first_row + offset;
        if let Some(row) = part.table.rows().get(index) {
            emitter.row(row, row_role(index), line_char, offset != last);
        }
    }
    let geometry = TableGeometry {
        first_line: part.table.first_line(),
        first_row: part.first_row,
        table_rows: part.table.rows().len(),
        galley_row: 0,
        row_starts: part.row_chars.clone(),
        cells: emitter.cells,
        columns: part.table.columns(),
        pipe_x: part.columns.pipe_x.clone(),
        pipe_width: part.columns.pipe_width,
        balanced: !delimiter_shown(context, part),
    };
    (emitter.job, geometry)
}

/// True when a highlight (a selection, a search match) shows characters of
/// the delimiter row in this slice: the rows beside it then stay in place,
/// so they never cover them.
fn delimiter_shown(context: &PartContext<'_>, part: &TablePart<'_>) -> bool {
    let (Some(offset), Some(row)) = (1usize.checked_sub(part.first_row), part.table.rows().get(1))
    else {
        return false;
    };
    part.row_chars.get(offset).is_some_and(|&start| {
        let end = start + row.char_len() + usize::from(row.crlf());
        context
            .segments
            .pieces(start..end)
            .any(|(_, kind)| kind.is_some())
    })
}

fn row_role(index: usize) -> Role {
    match index {
        0 => Role::Header,
        1 => Role::Rule,
        _ => Role::Body,
    }
}

struct RowEmitter<'a> {
    context: &'a PartContext<'a>,
    columns: &'a ColumnLayout,
    job: LayoutJob,
    cells: Vec<Range<usize>>,
}

impl RowEmitter<'_> {
    /// Emits one row starting at slice char `line_char`; `line_break` adds
    /// the row's `\n` to its closing pipe's section.
    fn row(&mut self, row: &GridRow, content: Role, line_char: usize, line_break: bool) {
        self.push(line_char..line_char + 1, 0.0, Role::Pipe);
        let mut x = self.columns.pipe_width;
        let last = row.cells().len().saturating_sub(1);
        for (column, cell) in row.cells().iter().enumerate() {
            let chars = line_char + cell.chars.start..line_char + cell.chars.end;
            x += self.push(chars.clone(), 0.0, content);
            let pipe_end = if column == last {
                line_char + row.char_len() + usize::from(row.crlf()) + usize::from(line_break)
            } else {
                chars.end + 1
            };
            let pipe_x = self.columns.pipe_x.get(column + 1).copied().unwrap_or(x);
            self.push(chars.end..pipe_end, pipe_x - x, Role::Pipe);
            x = pipe_x + self.columns.pipe_width;
            self.cells.push(chars);
        }
    }

    /// Pushes the highlight pieces of `chars` as sections, the first with
    /// `leading_space`. Returns the summed width of the pieces (zero for
    /// pipes, whose width the caller knows).
    fn push(&mut self, chars: Range<usize>, leading_space: f32, role: Role) -> f32 {
        let context = self.context;
        let mut leading = leading_space;
        let mut width = 0.0;
        for (piece, kind) in context.segments.pieces(chars) {
            let text = &context.text[context.segments.bytes(&piece)];
            let start = self.job.text.len();
            self.job.text.push_str(text);
            self.job.sections.push(LayoutSection {
                leading_space: leading,
                ..LayoutSection::new(
                    ByteIndex(start)..ByteIndex(self.job.text.len()),
                    piece_format(context.style, kind, role),
                )
            });
            leading = 0.0;
            if role != Role::Pipe {
                width += text_width(
                    context.ui,
                    text,
                    context.style.font_id,
                    context.pixels_per_point,
                );
            }
        }
        width
    }
}

fn piece_format(
    style: &HighlightLayoutStyle<'_>,
    kind: Option<HighlightKind>,
    role: Role,
) -> egui::TextFormat {
    let (color, background) = match (kind, role) {
        (None, Role::Pipe | Role::Rule) => (egui::Color32::TRANSPARENT, egui::Color32::TRANSPARENT),
        (None, Role::Header) => (style.heading_color, egui::Color32::TRANSPARENT),
        (kind, _) => style.colors(kind),
    };
    style.format(color, background)
}
