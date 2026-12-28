//! The Markdown spans of a laid-out slice: headings, fenced code, and the
//! code spans, emphasis and links of the other lines.
//!
//! Runs only when the view has Markdown on (`TextEditOptions::markdown`), and
//! classifies only on a layout cache miss, in one pass over the slice's
//! lines. It reads nothing beyond the slice: the fence state of each line
//! comes from the document's fence index, and a line whose state is not
//! known is styled as nothing (the layout is redone once the background scan
//! reaches it, as the fence states are part of the key). Inline spans are
//! found per line (per cell in a grid table, so none crosses a pipe) by the
//! scanner in `domain::markdown::inline`.
use super::super::highlighting::{MarkdownKind, MarkdownSpan};
use super::super::types::{MarkdownLayout, TextEditOptions};
use super::{DisplayTextMap, ViewportTextSlice};
use crate::app::capacity_metrics;
use crate::app::domain::MarkdownLayoutKey;
use crate::app::domain::markdown::{
    FenceIndex, FenceState, GridRow, GridTable, InlineKind, InlineSpans, TABLE_REACH_LINES,
    heading_level, may_hold_spans,
};
use crate::app::memory_budget::{self, BudgetCategory};
use std::ops::Range;
use std::sync::Arc;

/// The Markdown part of a layout cache key: the style, and what the fence
/// states of the slice's lines depend on.
pub(super) type SliceKey = MarkdownLayoutKey;

/// The text area a slice is laid out for.
#[derive(Clone, Copy)]
pub(super) struct TextPane {
    pub(super) width: f32,
    pub(super) pixels_per_point: f32,
}

/// The Markdown part of a slice's layout cache key: `None` with Markdown off
/// and for a long-line window, which starts mid-line and so cannot tell a
/// heading from text that only looks like one. A grid table in the slice
/// may reach [`TABLE_REACH_LINES`] lines beyond it, and its columns are aligned
/// for one scale, so the key covers those too, how the tables are shown (see
/// [`MarkdownLayoutKey::table_views`]), and the table budget's relief (see [`MarkdownLayoutKey::table_relief`]).
pub(super) fn slice_key(
    markdown: Option<MarkdownLayout<'_>>,
    lines: Range<usize>,
    long_line_window: bool,
    pane: TextPane,
    word_wrap: bool,
) -> Option<SliceKey> {
    let markdown = markdown.filter(|_| !long_line_window)?;
    let fences = markdown.fences.try_borrow().ok()?;
    let index = fences.index();
    let views = fences.views();
    let reach =
        lines.start.saturating_sub(TABLE_REACH_LINES)..lines.end.saturating_add(TABLE_REACH_LINES);
    Some(MarkdownLayoutKey {
        style: markdown.style,
        fences: index.layout_key(lines),
        table_fences: index.layout_key(reach),
        pixels_per_point_bits: pane.pixels_per_point.to_bits(),
        table_relief: memory_budget::relief_generation(BudgetCategory::MarkdownTables),
        table_retries: fences.tables().retries(),
        table_views: views.generation(),
        table_pane_bits: if word_wrap || views.any_by_pane() {
            pane.width.to_bits()
        } else {
            0
        },
    })
}

impl ViewportTextSlice<'_> {
    /// The Markdown part of this slice's layout cache key.
    pub(super) fn markdown_key(
        &self,
        options: TextEditOptions<'_>,
        pane: TextPane,
    ) -> Option<SliceKey> {
        options.markdown?;
        slice_key(
            options.markdown,
            self.start_line..self.end_line,
            self.virtual_width.is_some(),
            pane,
            options.word_wrap,
        )
    }

    /// Markdown spans of this slice in display chars; empty unless `key` is
    /// set. `tables` are the slice's grid tables.
    pub(super) fn markdown_spans(
        &self,
        options: TextEditOptions<'_>,
        key: Option<&SliceKey>,
        display_map: Option<&DisplayTextMap>,
        tables: &[Arc<GridTable>],
    ) -> Vec<MarkdownSpan> {
        let Some(fences) = options
            .markdown
            .filter(|_| key.is_some())
            .and_then(|markdown| markdown.fences.try_borrow().ok())
        else {
            return Vec::new();
        };
        let spans = classify(&self.text, fences.index(), self.start_line, tables);
        match display_map {
            None => spans,
            Some(map) => spans
                .into_iter()
                .filter_map(|span| {
                    Some(MarkdownSpan {
                        chars: map.doc_range_to_display(span.chars)?,
                        kind: span.kind,
                    })
                })
                .collect(),
        }
    }
}

/// The Markdown spans of `text` (the raw slice, starting at line
/// `first_line`, holding `tables`) in its chars, line breaks excluded.
pub(super) fn classify(
    text: &str,
    fences: &FenceIndex,
    first_line: usize,
    tables: &[Arc<GridTable>],
) -> Vec<MarkdownSpan> {
    if fences.frontier() <= first_line {
        return Vec::new(); // every line unknown: plain text
    }
    let mut classifier = Classifier {
        ascii: text.is_ascii(),
        start: 0,
        spans: Vec::new(),
        inline: InlineSpans::default(),
        tables,
    };
    let mut states = fences.line_states(first_line..usize::MAX);
    let mut line_count = 0;
    let mut last = None;
    for (number, (line, state)) in (first_line..).zip(text.split('\n').zip(states.by_ref())) {
        classifier.line(number, line, state);
        last = Some(state);
        line_count += 1;
    }
    capacity_metrics::record_markdown_parse_lines(line_count);
    let code = |state: Option<(FenceState, bool)>| {
        matches!(state, Some((FenceState::Inside { .. }, false)))
    };
    if code(last) && code(states.next()) {
        // The block goes on below the slice: an empty span at its end says
        // so (see `MarkdownKind::Code`).
        let end = classifier.start - 1;
        classifier.spans.push(MarkdownSpan {
            chars: end..end,
            kind: MarkdownKind::Code,
        });
    }
    classifier.spans
}

struct Classifier<'a> {
    ascii: bool,
    /// Char offset of the current line.
    start: usize,
    spans: Vec<MarkdownSpan>,
    inline: InlineSpans,
    /// The slice's grid tables not yet passed.
    tables: &'a [Arc<GridTable>],
}

impl<'a> Classifier<'a> {
    /// Classifies document line `number`, `line` (with its `\r`, if any).
    fn line(&mut self, number: usize, line: &str, (state, fence_line): (FenceState, bool)) {
        let content = line.strip_suffix('\r').unwrap_or(line);
        let chars = if self.ascii {
            content.len()
        } else {
            content.chars().count()
        };
        let whole = self.start..self.start + chars;
        match state {
            FenceState::Inside { .. } if fence_line => self.push(whole, MarkdownKind::Fence),
            FenceState::Inside { .. } => self.code(whole),
            FenceState::Outside => {
                let heading = heading_level(content).is_some();
                self.prose(number, content, whole, heading.then_some(0));
            }
            FenceState::Contained { heading } => {
                // The text before a contained heading's first `#` is only
                // blanks, `>` and list markers: ASCII, so its bytes are chars.
                let from = heading.then(|| content.find('#')).flatten();
                self.prose(number, content, whole, from);
            }
            FenceState::Unknown => {}
        }
        self.start += chars + (line.len() - content.len()) + 1;
    }

    /// A line of Markdown prose, at the top level or in a list or quote: a
    /// heading from char `heading` of it on, and its inline spans (per cell
    /// in a grid table).
    fn prose(&mut self, number: usize, content: &str, whole: Range<usize>, heading: Option<usize>) {
        if let Some(from) = heading {
            self.push(whole.start + from..whole.end, MarkdownKind::Heading);
        }
        self.inline.begin_line();
        match self.grid_row(number) {
            // One look at the whole row first: most rows hold no marker.
            Some(_) if !may_hold_spans(content) => {}
            Some(row) => {
                for cell in row.cells() {
                    self.inline
                        .scan(&content[cell.bytes.clone()], cell.bytes.start);
                }
            }
            None => self.inline.scan(content, 0),
        }
        if !self.inline.spans.is_empty() {
            self.push_inline(content, whole.start);
        }
    }

    /// The grid row at document line `number`, if a grid table holds it.
    fn grid_row(&mut self, number: usize) -> Option<&'a GridRow> {
        let passed = self
            .tables
            .iter()
            .take_while(|table| table.lines().end <= number)
            .count();
        let tables: &'a [Arc<GridTable>] = &self.tables[passed..];
        self.tables = tables;
        tables.first()?.row_at_line(number)
    }

    /// The inline spans found in `content`, which starts at char `start`.
    fn push_inline(&mut self, content: &str, start: usize) {
        let chars = CharOffsets::new(content, &self.inline);
        for span in &self.inline.spans {
            let kind = match span.kind {
                InlineKind::Marker => MarkdownKind::Marker,
                InlineKind::Code => MarkdownKind::InlineCode,
                InlineKind::Strong => MarkdownKind::Strong,
                InlineKind::Italic => MarkdownKind::Italic,
                InlineKind::Link => MarkdownKind::Link,
            };
            let range = chars.of(span.bytes.start)..chars.of(span.bytes.end);
            self.spans.push(MarkdownSpan {
                chars: start + range.start..start + range.end,
                kind,
            });
        }
    }

    /// A line of fenced code: one span with the code line before it when
    /// only a `\n` lies between them, so a block's lines are one section of
    /// the code font (a line break has no glyph, and an empty row of the
    /// code font is one editor row high, as a row of its glyphs is).
    fn code(&mut self, chars: Range<usize>) {
        match self.spans.last_mut() {
            Some(last) if last.kind == MarkdownKind::Code && last.chars.end + 1 == chars.start => {
                last.chars.end = chars.end;
            }
            _ => self.push(chars, MarkdownKind::Code),
        }
    }

    fn push(&mut self, chars: Range<usize>, kind: MarkdownKind) {
        if !chars.is_empty() {
            self.spans.push(MarkdownSpan { chars, kind });
        }
    }
}

/// Char offsets of the byte offsets where a line's inline spans start and
/// end: the byte offsets themselves on an ASCII line.
enum CharOffsets {
    Ascii,
    /// Sorted byte offsets and the char offset of each.
    Mapped(Vec<(usize, usize)>),
}

impl CharOffsets {
    fn new(content: &str, inline: &InlineSpans) -> Self {
        if content.is_ascii() {
            return Self::Ascii;
        }
        let mut bytes: Vec<usize> = inline
            .spans
            .iter()
            .flat_map(|span| [span.bytes.start, span.bytes.end])
            .collect();
        bytes.sort_unstable();
        bytes.dedup();
        let mut chars = content
            .char_indices()
            .map(|(byte, _)| byte)
            .chain(std::iter::once(content.len()))
            .enumerate();
        let mapped = bytes
            .into_iter()
            .filter_map(|byte| {
                let (char, _) = chars.find(|(_, at)| *at == byte)?;
                Some((byte, char))
            })
            .collect();
        Self::Mapped(mapped)
    }

    fn of(&self, byte: usize) -> usize {
        match self {
            Self::Ascii => byte,
            Self::Mapped(mapped) => mapped
                .binary_search_by_key(&byte, |(byte, _)| *byte)
                .map_or(byte, |index| mapped[index].1),
        }
    }
}
