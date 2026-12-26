//! The job of one grid table part: its rows in the slice, never wrapped and
//! aligned as the text around it, the pipes transparent, the columns aligned
//! with `leading_space`, and the delimiter row hidden: never drawn, and of
//! no height, so every row of the grid is one line of text high.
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
use crate::app::domain::markdown::{GridRow, GridTable};
use crate::app::domain::{SearchHighlightState, TableGeometry};
use eframe::egui;
use egui::text::{ByteIndex, LayoutJob, LayoutSection};
use std::ops::Range;

/// What the pieces of a table are drawn as.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    /// A pipe, with the line ending after a closing pipe: shown only when
    /// highlighted, so a selection still shows the source characters.
    Pipe,
    /// A piece of the delimiter row: never drawn and no height, whatever
    /// highlights it (it takes its width, so its pipes stay aligned).
    Hidden,
    /// A header cell: the heading colour.
    Header,
    Body,
}

/// The slice and how it is styled, shared by every part.
pub(super) struct PartContext<'a> {
    pub(super) ui: &'a egui::Ui,
    pub(super) text: &'a str,
    pub(super) segments: &'a StyledSegments,
    /// The slice's search matches, for the rule that marks one in the
    /// hidden delimiter row.
    pub(super) search: &'a SearchHighlightState,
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
        may_be_slow: part.table.may_be_slow(),
        galley_row: 0,
        row_starts: part.row_chars.clone(),
        cells: emitter.cells,
        columns: part.table.columns(),
        pipe_x: part.columns.pipe_x.clone(),
        pipe_width: part.columns.pipe_width,
        rule_mark: rule_mark(context, part),
    };
    (emitter.job, geometry)
}

/// The colour of a search match in the hidden delimiter row (the active
/// match's if it is one of them): the rule under the header is drawn in
/// it, as the match itself cannot be seen.
fn rule_mark(context: &PartContext<'_>, part: &TablePart<'_>) -> Option<egui::Color32> {
    let (Some(offset), Some(row)) = (1usize.checked_sub(part.first_row), part.table.rows().get(1))
    else {
        return None;
    };
    let start = *part.row_chars.get(offset)?;
    let end = start + row.char_len() + usize::from(row.crlf());
    let search = context.search;
    let first = search.ranges.partition_point(|range| range.end <= start);
    let hits = search.ranges[first..]
        .iter()
        .take_while(|range| range.start < end)
        .count();
    if hits == 0 {
        return None;
    }
    let matches = first..first + hits;
    let kind = if search
        .active_range_index
        .is_some_and(|active| matches.contains(&active))
    {
        HighlightKind::SearchActive
    } else {
        HighlightKind::SearchPassive
    };
    Some(context.style.colors(Some(kind)).1)
}

fn row_role(index: usize) -> Role {
    match index {
        0 => Role::Header,
        1 => Role::Hidden,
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
        let pipe = if content == Role::Hidden {
            Role::Hidden
        } else {
            Role::Pipe
        };
        self.push(line_char..line_char + 1, 0.0, pipe, false);
        let mut x = self.columns.pipe_width;
        let last = row.cells().len().saturating_sub(1);
        for (column, cell) in row.cells().iter().enumerate() {
            let chars = line_char + cell.chars.start..line_char + cell.chars.end;
            x += self.push(chars.clone(), 0.0, content, true);
            let pipe_end = if column == last {
                line_char + row.char_len() + usize::from(row.crlf()) + usize::from(line_break)
            } else {
                chars.end + 1
            };
            let pipe_x = self.columns.pipe_x.get(column + 1).copied().unwrap_or(x);
            self.push(chars.end..pipe_end, pipe_x - x, pipe, false);
            x = pipe_x + self.columns.pipe_width;
            self.cells.push(chars);
        }
    }

    /// Pushes the highlight pieces of `chars` as sections, the first with
    /// `leading_space`. Returns the summed width of the pieces when
    /// `measure` (a cell; the caller knows a pipe's width), else zero.
    fn push(&mut self, chars: Range<usize>, leading_space: f32, role: Role, measure: bool) -> f32 {
        let context = self.context;
        let mut leading = leading_space;
        let mut width = 0.0;
        for (piece, segment) in context.segments.pieces(chars) {
            let text = &context.text[context.segments.bytes(&piece)];
            let start = self.job.text.len();
            self.job.text.push_str(text);
            self.job.sections.push(LayoutSection {
                leading_space: leading,
                ..LayoutSection::new(
                    ByteIndex(start)..ByteIndex(self.job.text.len()),
                    piece_format(context.style, segment.kind, role),
                )
            });
            if segment.has_attributes()
                && role != Role::Hidden
                && let Some(section) = self.job.sections.last_mut()
            {
                context.style.decorate(&mut section.format, segment.attrs);
            }
            leading = 0.0;
            if measure {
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
        (_, Role::Hidden) => return hidden_format(style),
        (None, Role::Pipe) => (egui::Color32::TRANSPARENT, egui::Color32::TRANSPARENT),
        (None, Role::Header) => (style.heading_color, egui::Color32::TRANSPARENT),
        (kind, _) => style.colors(kind),
    };
    style.format(color, background)
}

/// The format of the hidden delimiter row: no ink, no background (egui
/// paints a background by the font's height, over the rows beside it) and
/// a line height of zero, which gives its row no height.
pub(super) fn hidden_format(style: &HighlightLayoutStyle<'_>) -> egui::TextFormat {
    egui::TextFormat {
        line_height: Some(0.0),
        ..style.format(egui::Color32::TRANSPARENT, egui::Color32::TRANSPARENT)
    }
}

/// Hides line `line` of `job` (its line break included), as a deferred
/// table's delimiter row: its rows then have the heights its grid will
/// give them.
pub(super) fn hide_line(job: &mut LayoutJob, line: usize, format: &egui::TextFormat) {
    let mut starts = std::iter::once(0)
        .chain(job.text.match_indices('\n').map(|(index, _)| index + 1))
        .skip(line);
    let Some(start) = starts.next() else {
        return;
    };
    let hidden = start..starts.next().unwrap_or(job.text.len());
    let sections = std::mem::take(&mut job.sections);
    job.sections.reserve(sections.len() + 2);
    for section in sections {
        split_section(section, &hidden, format, &mut job.sections);
    }
}

/// Pushes `section`, its bytes in `hidden` in `format` as a section of
/// their own.
fn split_section(
    section: LayoutSection,
    hidden: &Range<usize>,
    format: &egui::TextFormat,
    sections: &mut Vec<LayoutSection>,
) {
    let (from, to) = (section.byte_range.start.0, section.byte_range.end.0);
    let (start, end) = (hidden.start.clamp(from, to), hidden.end.clamp(from, to));
    if start == end {
        sections.push(section);
        return;
    }
    let pieces = [
        (from..start, &section.format),
        (start..end, format),
        (end..to, &section.format),
    ];
    for (bytes, piece_format) in pieces.into_iter().filter(|(bytes, _)| !bytes.is_empty()) {
        sections.push(LayoutSection {
            leading_space: if bytes.start == from {
                section.leading_space
            } else {
                0.0
            },
            wrap_indent: section.wrap_indent,
            ..LayoutSection::new(
                ByteIndex(bytes.start)..ByteIndex(bytes.end),
                piece_format.clone(),
            )
        });
    }
}
