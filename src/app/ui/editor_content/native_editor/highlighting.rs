use super::types::{EditorHighlightStyle, TextEditOptions};
use crate::app::capacity_metrics;
use crate::app::domain::{MarkdownStyle, ParagraphGalleys, SearchHighlightState};
use eframe::egui;
use std::ops::Range;
use std::sync::Arc;
use std::time::Instant;

mod attributes;
mod sweep;
use sweep::{Attrs, TextHighlightRange, merged_highlight_ranges, visit_highlight_segments};
pub(super) use sweep::{HighlightKind, MarkdownKind, MarkdownSpan, SegmentStyle};

pub(super) struct HighlightLayoutStyle<'a> {
    wrap_width: f32,
    word_wrap: bool,
    right_to_left_reading_order: bool,
    pub(super) font_id: &'a egui::FontId,
    pub(super) text_color: egui::Color32,
    pub(super) heading_color: egui::Color32,
    /// `None` with Markdown off.
    markdown: Option<MarkdownStyle>,
    /// What fenced code is laid out in; `None` with Markdown off.
    code: Option<attributes::CodeFont>,
    highlight: EditorHighlightStyle,
    dark_mode: bool,
}

impl<'a> HighlightLayoutStyle<'a> {
    /// The editor's style for a galley wrapped at `wrap_width`, holding the
    /// Markdown spans `markdown` (the code font is looked up only when one
    /// of them is fenced code).
    pub(super) fn new(
        ui: &egui::Ui,
        options: TextEditOptions<'a>,
        wrap_width: f32,
        markdown: &[MarkdownSpan],
    ) -> Self {
        let fenced = markdown.iter().any(|span| span.kind.is_fenced());
        Self {
            wrap_width,
            word_wrap: options.word_wrap,
            right_to_left_reading_order: options.right_to_left_reading_order,
            font_id: options.editor_font_id,
            text_color: options.text_color,
            heading_color: options
                .markdown
                .map_or(options.text_color, |markdown| markdown.style.heading_color),
            markdown: options.markdown.map(|markdown| markdown.style),
            code: options
                .markdown
                .filter(|_| fenced)
                .map(|_| attributes::CodeFont::beside(ui, options.editor_font_id)),
            highlight: options.highlight_style,
            dark_mode: ui.visuals().dark_mode,
        }
    }

    /// Text and background colour of a piece highlighted as `kind`.
    pub(super) fn colors(&self, kind: Option<HighlightKind>) -> (egui::Color32, egui::Color32) {
        segment_colors(kind, self)
    }

    /// The format of a segment styled `segment`.
    pub(super) fn segment_format(&self, segment: SegmentStyle) -> egui::TextFormat {
        let (color, background) = segment_colors(segment.kind, self);
        let mut format = self.format(color, background);
        self.decorate(&mut format, segment.attrs);
        format
    }

    /// Applies the Markdown attributes `attrs` to `format`, in place: a
    /// piece without one keeps the format it was built with.
    pub(super) fn decorate(&self, format: &mut egui::TextFormat, attrs: Attrs) {
        if attrs != Attrs::default() {
            attributes::decorate(format, attrs, self.markdown.as_ref(), self.code.as_ref());
        }
    }

    /// The format every piece of editor text uses, coloured.
    pub(super) fn format(
        &self,
        color: egui::Color32,
        background: egui::Color32,
    ) -> egui::TextFormat {
        egui::TextFormat {
            font_id: self.font_id.clone(),
            color,
            background,
            ..Default::default()
        }
    }
}

/// The highlights of one galley, in display chars.
#[derive(Clone)]
pub(super) struct GalleyHighlights<'a> {
    pub(super) search: &'a SearchHighlightState,
    pub(super) selection: Option<Range<usize>>,
    /// Markdown spans; empty with Markdown off.
    pub(super) markdown: &'a [MarkdownSpan],
}

pub(super) fn build_galley(
    ui: &egui::Ui,
    text: &str,
    options: TextEditOptions<'_>,
    highlights: GalleyHighlights<'_>,
    wrap_width: f32,
    paragraphs: &mut ParagraphGalleys,
) -> Arc<egui::Galley> {
    let started_at = Instant::now();
    let style = HighlightLayoutStyle::new(ui, options, wrap_width, highlights.markdown);
    let job = layout_job_with_highlights(text, highlights, style);
    let galley = paragraphs.layout(ui.ctx(), Arc::new(job));
    capacity_metrics::record_layout_job(text.len(), started_at.elapsed());
    galley
}

pub fn build_layouter(
    font_id: egui::FontId,
    word_wrap: bool,
    text_color: egui::Color32,
    highlight_style: EditorHighlightStyle,
    search_highlights: SearchHighlightState,
    selection_range: Option<Range<usize>>,
) -> super::types::LayouterFn {
    Box::new(move |ui: &egui::Ui, text: &str, wrap_width: f32| {
        let started_at = Instant::now();
        let job = layout_job_with_highlights(
            text,
            GalleyHighlights {
                search: &search_highlights,
                selection: selection_range.clone(),
                markdown: &[],
            },
            HighlightLayoutStyle {
                wrap_width,
                word_wrap,
                right_to_left_reading_order: false,
                font_id: &font_id,
                text_color,
                heading_color: text_color,
                markdown: None,
                code: None,
                highlight: highlight_style,
                dark_mode: ui.visuals().dark_mode,
            },
        );
        let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
        capacity_metrics::record_layout_job(text.len(), started_at.elapsed());
        galley
    })
}

pub(super) fn empty_job(style: &HighlightLayoutStyle<'_>) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = if style.word_wrap {
        style.wrap_width
    } else {
        f32::INFINITY
    };
    if style.right_to_left_reading_order {
        job.halign = egui::Align::RIGHT;
    }
    job
}

/// The highlight sweep of a whole slice, cut into pieces per part: what
/// [`layout_job_with_highlights`] emits, for any char range of the text.
pub(super) struct StyledSegments {
    map: CharByteMap,
    segments: Vec<(Range<usize>, SegmentStyle)>,
}

impl StyledSegments {
    pub(super) fn new(text: &str, highlights: GalleyHighlights<'_>) -> Self {
        let map = CharByteMap::build(text);
        let len = map.char_len();
        let merged = merged_highlight_ranges(highlights, len);
        let mut segments = Vec::with_capacity(merged.len() * 2 + 1);
        if merged.is_empty() {
            segments.push((0..len, SegmentStyle::default()));
        } else {
            visit_highlight_segments(&merged, len, |range, style| {
                segments.push((range, style));
            });
        }
        Self { map, segments }
    }

    /// The highlight pieces of `chars`, in order.
    pub(super) fn pieces(
        &self,
        chars: Range<usize>,
    ) -> impl Iterator<Item = (Range<usize>, SegmentStyle)> + '_ {
        let first = self
            .segments
            .partition_point(|(segment, _)| segment.end <= chars.start);
        self.segments[first..]
            .iter()
            .take_while(move |(segment, _)| segment.start < chars.end)
            .map(move |(segment, style)| {
                (
                    segment.start.max(chars.start)..segment.end.min(chars.end),
                    *style,
                )
            })
            .filter(|(piece, _)| !piece.is_empty())
    }

    pub(super) fn bytes(&self, chars: &Range<usize>) -> Range<usize> {
        self.map.byte_offset(chars.start)..self.map.byte_offset(chars.end)
    }
}

/// The job of an ordinary text part: the chars `chars` of `text`, exactly as
/// [`layout_job_with_highlights`] would emit them, with an explicit empty
/// section when the part is empty (an empty job lays out with no height).
pub(super) fn text_part_job(
    text: &str,
    segments: &StyledSegments,
    chars: Range<usize>,
    style: &HighlightLayoutStyle<'_>,
) -> egui::text::LayoutJob {
    let mut job = empty_job(style);
    for (piece, segment) in segments.pieces(chars) {
        let bytes = segments.bytes(&piece);
        append_job_segment(&mut job, &text[bytes], style.segment_format(segment));
    }
    if job.sections.is_empty() {
        job.sections.push(egui::text::LayoutSection::new(
            egui::text::ByteIndex(0)..egui::text::ByteIndex(0),
            style.format(style.text_color, egui::Color32::TRANSPARENT),
        ));
    }
    job
}

fn layout_job_with_highlights(
    text: &str,
    highlights: GalleyHighlights<'_>,
    style: HighlightLayoutStyle<'_>,
) -> egui::text::LayoutJob {
    let mut job = empty_job(&style);

    let char_to_byte = CharByteMap::build(text);
    let text_char_len = char_to_byte.char_len();
    let continued = highlights
        .markdown
        .last()
        .is_some_and(|span| span.chars.is_empty());
    let highlights = merged_highlight_ranges(highlights, text_char_len);

    if highlights.is_empty() {
        append_plain_text_segment(&mut job, text, &style);
        return job;
    }

    append_highlighted_segments(&mut job, text, &char_to_byte, &highlights, &style);
    if continued {
        // Further up, a line of a block is followed by the next one, in
        // the same section: no line break of its own.
        job.sections.pop_if(|section| section.byte_range.is_empty());
    }
    job
}

fn append_plain_text_segment(
    job: &mut egui::text::LayoutJob,
    text: &str,
    style: &HighlightLayoutStyle<'_>,
) {
    append_job_segment(
        job,
        text,
        style.format(style.text_color, egui::Color32::TRANSPARENT),
    );
}

fn append_highlighted_segments(
    job: &mut egui::text::LayoutJob,
    text: &str,
    char_to_byte: &CharByteMap,
    highlights: &[TextHighlightRange],
    style: &HighlightLayoutStyle<'_>,
) {
    job.text.reserve(text.len());
    job.sections.reserve(highlights.len() * 2 + 1);
    let mut last = SegmentStyle::default();
    visit_highlight_segments(highlights, char_to_byte.char_len(), |segment, styled| {
        let bytes = char_to_byte.byte_offset(segment.start)..char_to_byte.byte_offset(segment.end);
        append_job_segment(job, &text[bytes], style.segment_format(styled));
        last = styled;
    });
    // A line ending in a span (a heading, a fenced line) is followed by the
    // plain segment of its line break, which its paragraph ends with as an
    // empty section. The slice's last line ends the same way, so that its
    // paragraph is the one laid out while the line was further up (Markdown
    // view only: with it off, no job changes).
    if style.markdown.is_some() && last != SegmentStyle::default() {
        let end = egui::text::ByteIndex(job.text.len());
        job.sections.push(egui::text::LayoutSection::new(
            end..end,
            style.format(style.text_color, egui::Color32::TRANSPARENT),
        ));
    }
}

fn segment_colors(
    kind: Option<HighlightKind>,
    style: &HighlightLayoutStyle<'_>,
) -> (egui::Color32, egui::Color32) {
    match kind {
        Some(HighlightKind::Selection | HighlightKind::SearchActive) => (
            style.highlight.text_color(),
            style.highlight.active_background(style.dark_mode),
        ),
        Some(HighlightKind::SearchPassive) => (
            style.highlight.text_color(),
            style.highlight.passive_background(),
        ),
        Some(HighlightKind::Heading) => (style.heading_color, egui::Color32::TRANSPARENT),
        Some(
            kind @ (HighlightKind::Marker
            | HighlightKind::Link
            | HighlightKind::Code
            | HighlightKind::Strong),
        ) => (
            style
                .markdown
                .map_or(style.text_color, |markdown| match kind {
                    HighlightKind::Marker => markdown.marker_color,
                    HighlightKind::Link => markdown.link_color,
                    HighlightKind::Code => markdown.code_color,
                    _ => markdown.strong_color,
                }),
            egui::Color32::TRANSPARENT,
        ),
        None => (style.text_color, egui::Color32::TRANSPARENT),
    }
}

fn append_job_segment(job: &mut egui::text::LayoutJob, text: &str, format: egui::TextFormat) {
    if text.is_empty() {
        return;
    }
    job.append(text, 0.0, format);
}

enum CharByteMap {
    /// All ASCII: char offset == byte offset, no allocation needed.
    Ascii { len: usize },
    /// Non-ASCII: lookup table from char index to byte offset.
    Map(Vec<usize>),
}

impl CharByteMap {
    fn build(text: &str) -> Self {
        if text.is_ascii() {
            CharByteMap::Ascii { len: text.len() }
        } else {
            let mut offsets: Vec<usize> = text.char_indices().map(|(offset, _)| offset).collect();
            offsets.push(text.len());
            CharByteMap::Map(offsets)
        }
    }

    fn char_len(&self) -> usize {
        match self {
            CharByteMap::Ascii { len } => *len,
            CharByteMap::Map(offsets) => offsets.len().saturating_sub(1),
        }
    }

    fn byte_offset(&self, char_index: usize) -> usize {
        match self {
            CharByteMap::Ascii { .. } => char_index,
            CharByteMap::Map(offsets) => offsets[char_index],
        }
    }
}

#[cfg(test)]
#[path = "highlighting/style_tests.rs"]
mod style_tests;
