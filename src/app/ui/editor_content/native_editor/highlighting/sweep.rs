//! The highlight sweep: the ranges a galley is highlighted with (selection,
//! search matches, Markdown spans) cut into segments of one style each.
//!
//! A segment's colour comes from one kind, the first in [`HIGHLIGHT_PRIORITY`]
//! among the ranges covering it, so a selection or search hit recolours a
//! heading. Attributes (the slant of emphasis, say) are swept independently
//! and kept under any colour.
use super::GalleyHighlights;
use crate::app::domain::SearchHighlightState;
use std::ops::Range;

/// What colours a segment. The Markdown kinds are text colours only (a
/// code span's chip is an attribute), below every search and selection
/// highlight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app::ui::editor_content::native_editor) enum HighlightKind {
    Selection,
    SearchActive,
    SearchPassive,
    /// Delimiters of emphasis and code spans, and all of a link but its
    /// text: dimmed.
    Marker,
    Link,
    Heading,
    /// Code spans and fenced code.
    Code,
    Strong,
}

/// Indexed by `HighlightKind as usize`.
const HIGHLIGHT_PRIORITY: [HighlightKind; 8] = [
    HighlightKind::Selection,
    HighlightKind::SearchActive,
    HighlightKind::SearchPassive,
    HighlightKind::Marker,
    HighlightKind::Link,
    HighlightKind::Heading,
    HighlightKind::Code,
    HighlightKind::Strong,
];

/// Attributes a segment keeps whatever colours it: bit flags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app::ui::editor_content::native_editor) struct Attrs(u8);

const ITALIC: usize = 0;
const CHIP: usize = 1;
const MONO: usize = 2;
const UNDERLINE: usize = 3;

const KINDS: usize = HIGHLIGHT_PRIORITY.len();
/// What the slots after the kinds set: attributes, and for a line of fenced
/// code or a fence line a colour too (such a line holds no other Markdown
/// span, so only a selection or search highlight, ahead of it, competes).
const LINE_AND_ATTRIBUTE_SLOTS: [(Option<HighlightKind>, u8); 5] = [
    (None, 1 << ITALIC),
    (None, 1 << CHIP),
    (Some(HighlightKind::Code), 1 << MONO),
    (Some(HighlightKind::Marker), 1 << MONO),
    (None, 1 << UNDERLINE),
];
const SLOTS: usize = KINDS + LINE_AND_ATTRIBUTE_SLOTS.len();

impl Attrs {
    /// Emphasis: drawn slanted.
    pub(in crate::app::ui::editor_content::native_editor) fn italic(self) -> bool {
        self.0 & 1 << ITALIC != 0
    }

    /// A code span: drawn on a chip.
    pub(in crate::app::ui::editor_content::native_editor) fn chip(self) -> bool {
        self.0 & 1 << CHIP != 0
    }

    /// A link's text: drawn underlined.
    pub(in crate::app::ui::editor_content::native_editor) fn underlined(self) -> bool {
        self.0 & 1 << UNDERLINE != 0
    }

    /// Fenced code: drawn in the code font, one editor row high.
    pub(in crate::app::ui::editor_content::native_editor) fn mono(self) -> bool {
        self.0 & 1 << MONO != 0
    }
}

/// The style of one segment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app::ui::editor_content::native_editor) struct SegmentStyle {
    pub(in crate::app::ui::editor_content::native_editor) kind: Option<HighlightKind>,
    pub(in crate::app::ui::editor_content::native_editor) attrs: Attrs,
}

impl SegmentStyle {
    /// Whether a Markdown attribute (slant, chip, underline, code font) applies.
    pub(in crate::app::ui::editor_content::native_editor) fn has_attributes(self) -> bool {
        self.attrs != Attrs::default()
    }
}

/// What a Markdown span of a slice is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app::ui::editor_content::native_editor) enum MarkdownKind {
    /// A heading line, its line break excluded.
    Heading,
    /// Lines of a fenced code block between its fence lines (consecutive
    /// lines are one span, their line breaks included). An empty span at the
    /// slice's end: its last line is fenced code that goes on below it.
    Code,
    /// A fence line (opening or closing).
    Fence,
    /// Delimiters of emphasis or of a code span, and a link's address.
    Marker,
    Strong,
    Italic,
    /// A code span, its backticks included.
    InlineCode,
    /// The text of a link.
    Link,
}

/// A Markdown span of a slice, in display chars.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app::ui::editor_content::native_editor) struct MarkdownSpan {
    pub(in crate::app::ui::editor_content::native_editor) chars: Range<usize>,
    pub(in crate::app::ui::editor_content::native_editor) kind: MarkdownKind,
}

impl MarkdownKind {
    /// A line of a fenced code block or a fence line: drawn in the code font.
    pub(in crate::app::ui::editor_content::native_editor) fn is_fenced(self) -> bool {
        matches!(self, Self::Code | Self::Fence)
    }

    /// The sweep slots this kind of span sets: one, and a code span's chip.
    fn slots(self) -> &'static [usize] {
        match self {
            Self::Heading => &[HighlightKind::Heading as usize],
            Self::Marker => &[HighlightKind::Marker as usize],
            Self::Strong => &[HighlightKind::Strong as usize],
            Self::Link => &[HighlightKind::Link as usize, KINDS + 4],
            Self::Italic => &[KINDS],
            Self::InlineCode => &[HighlightKind::Code as usize, KINDS + 1],
            Self::Code => &[KINDS + 2],
            Self::Fence => &[KINDS + 3],
        }
    }
}

/// A range and the sweep slot it sets: a kind (`kind as usize`), or one of
/// [`LINE_AND_ATTRIBUTE_SLOTS`] after them.
#[derive(Clone)]
pub(super) struct TextHighlightRange {
    range: Range<usize>,
    slot: usize,
}

pub(super) fn visit_highlight_segments(
    highlights: &[TextHighlightRange],
    len: usize,
    mut visit: impl FnMut(Range<usize>, SegmentStyle),
) {
    let mut events = Vec::with_capacity(highlights.len() * 2);
    for highlight in highlights {
        if valid_highlight_range(&highlight.range, len) {
            events.push((highlight.range.start, highlight.slot, 1_i32));
            events.push((highlight.range.end, highlight.slot, -1_i32));
        }
    }
    // In order already unless a selection, a search hit or emphasis overlaps
    // another span; then mostly in order, which a merge sort makes use of.
    if !events.is_sorted_by_key(|event| event.0) {
        events.sort_by_key(|event| event.0);
    }
    let mut active = [0_i32; SLOTS];
    let mut position = 0;
    let mut index = 0;
    while position < len {
        while index < events.len() && events[index].0 == position {
            let (_, slot, delta) = events[index];
            active[slot] += delta;
            index += 1;
        }
        let end = events.get(index).map_or(len, |event| event.0);
        visit(position..end, segment_style(&active));
        position = end;
    }
}

/// The style of a segment covered by the `active` counts of each slot: the
/// colour of the first active slot that has one (selection first), and the
/// attributes of every active slot.
fn segment_style(active: &[i32; SLOTS]) -> SegmentStyle {
    let mut style = SegmentStyle::default();
    for (count, (kind, attrs)) in active.iter().zip(SLOT_EFFECTS) {
        if *count > 0 {
            style.kind = style.kind.or(kind);
            style.attrs.0 |= attrs;
        }
    }
    style
}

/// What each slot sets: [`HIGHLIGHT_PRIORITY`], then
/// [`LINE_AND_ATTRIBUTE_SLOTS`].
const SLOT_EFFECTS: [(Option<HighlightKind>, u8); SLOTS] = {
    let mut effects = [(None, 0); SLOTS];
    let mut slot = 0;
    while slot < SLOTS {
        effects[slot] = if slot < KINDS {
            (Some(HIGHLIGHT_PRIORITY[slot]), 0)
        } else {
            LINE_AND_ATTRIBUTE_SLOTS[slot - KINDS]
        };
        slot += 1;
    }
    effects
};

pub(super) fn merged_highlight_ranges(
    sources: GalleyHighlights<'_>,
    text_char_len: usize,
) -> Vec<TextHighlightRange> {
    let mut highlights = Vec::new();
    push_selection_highlight(&mut highlights, sources.selection, text_char_len);
    push_search_highlights(&mut highlights, sources.search, text_char_len);
    highlights.extend(
        sources
            .markdown
            .iter()
            .filter(|span| valid_highlight_range(&span.chars, text_char_len))
            .flat_map(|span| {
                span.kind.slots().iter().map(|&slot| TextHighlightRange {
                    range: span.chars.clone(),
                    slot,
                })
            }),
    );
    highlights
}

fn push_selection_highlight(
    highlights: &mut Vec<TextHighlightRange>,
    selection_range: Option<Range<usize>>,
    text_char_len: usize,
) {
    if let Some(range) = selection_range.filter(|range| range.end <= text_char_len) {
        highlights.push(TextHighlightRange {
            range,
            slot: HighlightKind::Selection as usize,
        });
    }
}

fn push_search_highlights(
    highlights: &mut Vec<TextHighlightRange>,
    search_highlights: &SearchHighlightState,
    text_char_len: usize,
) {
    for (index, range) in search_highlights.ranges.iter().enumerate() {
        if valid_highlight_range(range, text_char_len) {
            highlights.push(TextHighlightRange {
                range: range.clone(),
                slot: search_highlight_kind(search_highlights, index) as usize,
            });
        }
    }
}

fn valid_highlight_range(range: &Range<usize>, text_char_len: usize) -> bool {
    range.start < range.end && range.end <= text_char_len
}

fn search_highlight_kind(search_highlights: &SearchHighlightState, index: usize) -> HighlightKind {
    if search_highlights.active_range_index == Some(index) {
        HighlightKind::SearchActive
    } else {
        HighlightKind::SearchPassive
    }
}

#[cfg(test)]
#[path = "sweep_tests.rs"]
mod tests;
