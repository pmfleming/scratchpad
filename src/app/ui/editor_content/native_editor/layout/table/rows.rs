//! The job of one grid table part: its rows in the slice, never wrapped and
//! aligned as the text around it, the pipes transparent, the columns aligned
//! with `leading_space`, and the delimiter row hidden: never drawn, and of
//! no height, so every row of the grid is one line of text high.
//!
//! Sections are pushed one per highlight piece, never merged (merging a pipe
//! into a neighbour of the same format would shape across it). The gap
//! before each closing pipe is computed from the widths of the pieces this
//! row actually emits, so a highlight that splits a cell (and loses a
//! kerning pair) cannot move a column. In a column narrower than its padding
//! (see `widths`) the padding after the text is drawn closer together.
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
pub(super) enum Role {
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
    let mut emitter = RowEmitter::new(context, part);
    let last = part.row_chars.len().saturating_sub(1);
    for (offset, &line_char) in part.row_chars.iter().enumerate() {
        let index = part.first_row + offset;
        if let Some(row) = part.table.rows().get(index) {
            emitter.row(row, row_role(index), line_char, offset != last);
        }
    }
    let geometry = table_geometry(context, part, emitter.cells);
    (emitter.job, geometry)
}

/// The geometry of `part` with the cells `cells`, its galley row and wrapped
/// lines still unknown.
pub(super) fn table_geometry(
    context: &PartContext<'_>,
    part: &TablePart<'_>,
    cells: Vec<Range<usize>>,
) -> TableGeometry {
    TableGeometry {
        first_line: part.table.first_line(),
        first_row: part.first_row,
        table_rows: part.table.rows().len(),
        may_be_slow: part.table.may_be_slow(),
        wraps: part.columns.wraps,
        galley_row: 0,
        row_starts: part.row_chars.clone(),
        cells,
        columns: part.table.columns(),
        pipe_x: part.columns.pipe_x.clone(),
        pipe_width: part.columns.pipe_width,
        line_inset: part.columns.line_inset,
        pipe_growth: part.columns.pipe_growth,
        kept_columns: part.columns.kept,
        rule_mark: rule_mark(context, part),
        wrapped: None,
    }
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

pub(super) fn row_role(index: usize) -> Role {
    match index {
        0 => Role::Header,
        1 => Role::Hidden,
        _ => Role::Body,
    }
}

/// The space around the chars of a piece.
#[derive(Clone, Copy, Default)]
pub(super) struct Gap {
    /// Before the first.
    leading: f32,
    /// Between them, besides their own; negative brings them together.
    spacing: f32,
}

impl Gap {
    fn before(leading: f32) -> Self {
        Self {
            leading,
            ..Self::default()
        }
    }
}

pub(super) struct RowEmitter<'a> {
    pub(super) context: &'a PartContext<'a>,
    pub(super) columns: &'a ColumnLayout,
    job: LayoutJob,
    pub(super) cells: Vec<Range<usize>>,
}

impl<'a> RowEmitter<'a> {
    pub(super) fn new(context: &'a PartContext<'a>, part: &TablePart<'a>) -> Self {
        Self {
            context,
            columns: part.columns,
            job: unwrapped_job(context),
            cells: Vec::with_capacity(part.row_chars.len() * part.table.columns()),
        }
    }

    /// The job of what was emitted since the last one was taken.
    pub(super) fn take_job(&mut self) -> LayoutJob {
        std::mem::replace(&mut self.job, unwrapped_job(self.context))
    }

    /// The summed width of the pieces of `chars`.
    pub(super) fn width(&self, chars: &Range<usize>) -> f32 {
        let context = self.context;
        let pieces = context.segments.pieces(chars.clone());
        pieces
            .map(|(piece, _)| self.text_width(&context.text[context.segments.bytes(&piece)]))
            .sum()
    }

    fn text_width(&self, text: &str) -> f32 {
        let context = self.context;
        let font = context.style.font_id;
        text_width(context.ui, text, font, context.pixels_per_point)
    }

    /// The padding before text that wraps in a column with `room` for it: a
    /// blank, but only what leaves a character's width.
    pub(super) fn narrow_padding(&self, room: f32) -> f32 {
        let character = self.context.style.font_id.size;
        self.text_width(" ").min(room - character).max(0.0)
    }

    /// Pushes `chars`, padding that takes `natural`, in `shown` if that is
    /// less: each char takes its share, so that none is drawn left of the one
    /// before it. Returns how far the last one, as wide as ever, goes past
    /// the end.
    pub(super) fn squeezed(
        &mut self,
        chars: Range<usize>,
        (natural, shown): (f32, f32),
        role: Role,
    ) -> f32 {
        if shown >= natural {
            self.push(chars, Gap::default(), role, false);
            return 0.0;
        }
        let text = &self.context.text[self.context.segments.bytes(&chars)];
        let mut over = 0.0;
        let mut start = chars.start;
        for run in text.as_bytes().chunk_by(|a, b| a == b) {
            // Padding is of one byte each.
            let one = run.first().map_or(0.0, |byte| {
                self.text_width(char::from(*byte).encode_utf8(&mut [0; 4]))
            });
            let spacing = one * (shown / natural - 1.0);
            // Spacing is added before each glyph but a galley's first.
            let first = if self.job.text.is_empty() {
                0.0
            } else {
                -spacing
            };
            let gap = Gap {
                leading: first - over,
                spacing,
            };
            self.push(start..start + run.len(), gap, role, false);
            start += run.len();
            over = -spacing;
        }
        over
    }

    /// The content of column `column`'s cell, from x `x` on. Returns the x
    /// after it.
    pub(super) fn cell(
        &mut self,
        chars: Range<usize>,
        column: usize,
        content: Role,
        x: f32,
    ) -> f32 {
        let next_pipe = self.columns.pipe_x.get(column + 1).copied();
        x + match next_pipe.filter(|_| self.columns.narrowed) {
            Some(pipe_x) => self.narrowed_cell(chars, content, x, pipe_x),
            None => self.push(chars, Gap::default(), content, true),
        }
    }

    /// Pipe number `pipe` of the row with the chars that follow it (`chars`),
    /// at its place; what is before it ends at `x`. Returns the x after it.
    pub(super) fn pipe_at(&mut self, chars: Range<usize>, pipe: usize, role: Role, x: f32) -> f32 {
        let pipe_x = self.columns.pipe_x.get(pipe).copied().unwrap_or(x);
        self.push(chars, Gap::before(pipe_x - x), role, false);
        pipe_x + self.columns.pipe_width
    }

    /// The content of a cell from x `x` in a table with narrowed columns:
    /// padding that would cross the pipe at `pipe_x` is brought together, and
    /// so are the dashes of the hidden row. One that fits as it is is the text
    /// that was measured, and stays one piece: another is shaped anew. Returns
    /// the width it is laid out in.
    fn narrowed_cell(&mut self, chars: Range<usize>, content: Role, x: f32, pipe_x: f32) -> f32 {
        let whole = self.width(&chars);
        if whole <= pipe_x - x {
            self.push(chars, Gap::default(), content, false);
            return whole;
        }
        let text = &self.context.text[self.context.segments.bytes(&chars)];
        let kept = match content {
            Role::Hidden => 0,
            _ => chars.len() - (text.len() - text.trim_end_matches([' ', '\t']).len()),
        };
        let kept = chars.start..chars.start + kept;
        let rest = kept.end..chars.end;
        let width = self.push(kept, Gap::default(), content, true);
        let natural = self.width(&rest);
        let shown = natural.min((pipe_x - x - width).max(0.0));
        width + shown + self.squeezed(rest, (natural, shown), content)
    }

    /// Emits one row starting at slice char `line_char`; `line_break` adds
    /// the row's `\n` to its closing pipe's section.
    pub(super) fn row(&mut self, row: &GridRow, content: Role, line_char: usize, line_break: bool) {
        let pipe = if content == Role::Hidden {
            Role::Hidden
        } else {
            Role::Pipe
        };
        self.push(line_char..line_char + 1, Gap::default(), pipe, false);
        let mut x = self.columns.pipe_width;
        let last = row.cells().len().saturating_sub(1);
        for (column, cell) in row.cells().iter().enumerate() {
            let chars = line_char + cell.chars.start..line_char + cell.chars.end;
            x = self.cell(chars.clone(), column, content, x);
            let pipe_end = if column == last {
                line_char + row.char_len() + usize::from(row.crlf()) + usize::from(line_break)
            } else {
                chars.end + 1
            };
            x = self.pipe_at(chars.end..pipe_end, column + 1, pipe, x);
            self.cells.push(chars);
        }
    }

    /// Pushes the highlight pieces of `chars` as sections, spaced by `gap`.
    /// Returns the summed width of the pieces when `measure` (a cell; the
    /// caller knows a pipe's width), else zero.
    pub(super) fn push(&mut self, chars: Range<usize>, gap: Gap, role: Role, measure: bool) -> f32 {
        let context = self.context;
        let mut leading = gap.leading;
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
            if let Some(section) = self.job.sections.last_mut() {
                section.format.extra_letter_spacing = gap.spacing;
                if segment.has_attributes() && role != Role::Hidden {
                    context.style.decorate(&mut section.format, segment.attrs);
                }
            }
            leading = 0.0;
            if measure {
                width += self.text_width(text);
            }
        }
        width
    }
}

fn unwrapped_job(context: &PartContext<'_>) -> LayoutJob {
    let mut job = empty_job(context.style);
    job.wrap.max_width = f32::INFINITY;
    job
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
