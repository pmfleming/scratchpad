//! Markdown heading colour for a laid-out slice.
//!
//! Runs only when the view has Markdown on (`TextEditOptions::markdown`), and
//! classifies only on a layout cache miss. It reads nothing beyond the slice:
//! the fence state of each line comes from the document's fence index, and a
//! line whose state is not known to be outside a fence is never a heading.
use super::super::types::{MarkdownLayout, TextEditOptions};
use super::{DisplayTextMap, ViewportTextSlice};
use crate::app::capacity_metrics;
use crate::app::domain::MarkdownLayoutKey;
use crate::app::domain::markdown::{FenceIndex, FenceState, MAX_TABLE_ROWS, heading_level};
use crate::app::memory_budget::{self, BudgetCategory};
use std::ops::Range;

/// The Markdown part of a layout cache key: the style, and what the fence
/// states of the slice's lines depend on.
pub(super) type SliceKey = MarkdownLayoutKey;

/// The Markdown part of a slice's layout cache key: `None` with Markdown off
/// and for a long-line window, which starts mid-line and so cannot tell a
/// heading from text that only looks like one. A grid table in the slice
/// may reach [`MAX_TABLE_ROWS`] lines beyond it, and its columns are aligned
/// for one scale, so the key covers those too, and the table budget's
/// relief (see [`MarkdownLayoutKey::table_relief`]).
pub(super) fn slice_key(
    markdown: Option<MarkdownLayout<'_>>,
    lines: Range<usize>,
    long_line_window: bool,
    pixels_per_point: f32,
) -> Option<SliceKey> {
    let markdown = markdown.filter(|_| !long_line_window)?;
    let fences = markdown.fences.try_borrow().ok()?;
    let index = fences.index();
    let reach =
        lines.start.saturating_sub(MAX_TABLE_ROWS)..lines.end.saturating_add(MAX_TABLE_ROWS);
    Some(MarkdownLayoutKey {
        style: markdown.style,
        fences: index.layout_key(lines),
        table_fences: index.layout_key(reach),
        pixels_per_point_bits: pixels_per_point.to_bits(),
        table_relief: memory_budget::relief_generation(BudgetCategory::MarkdownTables),
    })
}

impl ViewportTextSlice<'_> {
    /// The Markdown part of this slice's layout cache key.
    pub(super) fn markdown_key(
        &self,
        options: TextEditOptions<'_>,
        pixels_per_point: f32,
    ) -> Option<SliceKey> {
        options.markdown?;
        slice_key(
            options.markdown,
            self.start_line..self.end_line,
            self.virtual_width.is_some(),
            pixels_per_point,
        )
    }

    /// Heading ranges of this slice in display chars; empty unless `key` is set.
    pub(super) fn headings(
        &self,
        options: TextEditOptions<'_>,
        key: Option<&SliceKey>,
        display_map: Option<&DisplayTextMap>,
    ) -> Vec<Range<usize>> {
        display_heading_ranges(
            options.markdown,
            key,
            &self.text,
            self.start_line,
            display_map,
        )
    }
}

/// Heading ranges of `text` (the raw slice, starting at line `first_line`),
/// mapped into display chars through `display_map` (a replace preview or
/// visible control characters). Empty unless `key` is set.
pub(super) fn display_heading_ranges(
    markdown: Option<MarkdownLayout<'_>>,
    key: Option<&SliceKey>,
    text: &str,
    first_line: usize,
    display_map: Option<&DisplayTextMap>,
) -> Vec<Range<usize>> {
    let Some(fences) = markdown
        .filter(|_| key.is_some())
        .and_then(|markdown| markdown.fences.try_borrow().ok())
    else {
        return Vec::new();
    };
    let ranges = heading_ranges(text, fences.index(), first_line);
    match display_map {
        None => ranges,
        Some(map) => ranges
            .into_iter()
            .filter_map(|range| map.doc_range_to_display(range))
            .collect(),
    }
}

/// Char ranges of the heading lines of `text`, line breaks excluded, among
/// the lines whose fence state is `Outside`.
pub(super) fn heading_ranges(
    text: &str,
    fences: &FenceIndex,
    first_line: usize,
) -> Vec<Range<usize>> {
    if fences.frontier() <= first_line {
        return Vec::new(); // every line unknown: plain text
    }
    let ascii = text.is_ascii();
    let line_count = text.split('\n').count();
    let mut ranges = Vec::new();
    let mut start = 0;
    let states = fences.states(first_line..first_line.saturating_add(line_count));
    for (line, state) in text.split('\n').zip(states) {
        let content = line.strip_suffix('\r').unwrap_or(line);
        let chars = if ascii {
            content.len()
        } else {
            content.chars().count()
        };
        if state == FenceState::Outside && heading_level(content).is_some() {
            ranges.push(start..start + chars);
        }
        start += chars + (line.len() - content.len()) + 1;
    }
    capacity_metrics::record_markdown_parse_lines(line_count);
    ranges
}
