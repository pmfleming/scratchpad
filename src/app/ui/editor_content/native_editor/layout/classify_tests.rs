//! The one pass that classifies a slice's lines: headings, fenced code and
//! fence lines, and inline spans (per cell in a grid table).
use super::markdown::classify;
use crate::app::domain::BufferState;
use crate::app::domain::markdown::{DocumentFences, FenceIndexStatus, SliceLines};
use crate::app::ui::editor_content::native_editor::highlighting::MarkdownKind;

/// The spans of `text` (first line 0) as `Kind(text)`, by start, the longer
/// first; `steps` limits the fence scan to that many 4-byte steps.
fn classified(text: &str, steps: Option<usize>) -> Vec<String> {
    let _metrics = crate::app::capacity_metrics::markdown_work_guard();
    let mut buffer = BufferState::new("a.md".into(), text.into(), None);
    let mut fences = scanned_fences(&mut buffer, steps);
    let tables = fences.grid_tables(
        buffer.document().piece_tree(),
        SliceLines {
            text,
            first_line: 0,
        },
    );
    let mut spans = classify(text, fences.index(), 0, &tables);
    spans.sort_by_key(|span| (span.chars.start, std::cmp::Reverse(span.chars.end)));
    let chars: Vec<char> = text.chars().collect();
    spans
        .iter()
        .map(|span| {
            let text: String = chars[span.chars.clone()].iter().collect();
            format!("{}({text})", kind_name(span.kind))
        })
        .collect()
}

/// `buffer`'s fences with its index scanned `steps` steps of 4 bytes, or
/// to the end (and checked complete) when `steps` is `None`.
fn scanned_fences(buffer: &mut BufferState, steps: Option<usize>) -> DocumentFences {
    let mut fences = DocumentFences::start(buffer.document_mut());
    let mut job = fences
        .index_mut()
        .begin_scan(1, buffer.document().snapshot());
    for _ in 0..steps.unwrap_or(usize::MAX) {
        let step = job.step(if steps.is_some() { 4 } else { 1 << 20 });
        if let Some(batch) = step.batch {
            fences.index_mut().apply_batch(batch);
        }
        if step.finished {
            break;
        }
    }
    if steps.is_none() {
        assert_eq!(fences.index().status(), FenceIndexStatus::Complete);
    }
    fences
}

/// How a span's kind is written in the expected lists.
fn kind_name(kind: MarkdownKind) -> &'static str {
    match kind {
        MarkdownKind::Heading => "H",
        MarkdownKind::Code => "Code",
        MarkdownKind::Fence => "Fence",
        MarkdownKind::Marker => "M",
        MarkdownKind::Strong => "S",
        MarkdownKind::Italic => "I",
        MarkdownKind::InlineCode => "C",
    }
}

#[test]
fn each_line_is_classified_by_its_fence_state() {
    for (case, text, expected) in [
        (
            "fence open, body, close",
            "```rust\n*a*\n\n```\n*b*",
            &[
                "Fence(```rust)",
                "Code(*a*\n)",
                "Fence(```)",
                "M(*)",
                "I(b)",
                "M(*)",
            ][..],
        ),
        (
            "heading with emphasis",
            "# T *x*",
            &["H(# T *x*)", "M(*)", "I(x)", "M(*)"],
        ),
        (
            "unclosed fence: no heading, no emphasis",
            "~~~\n# h\n**b**",
            &["Fence(~~~)", "Code(# h\n**b**)"],
        ),
        (
            "a block's lines are one span, a blank line between them included",
            "```\n\na\n\nb\n\n```",
            &["Fence(```)", "Code(a\n\nb\n)", "Fence(```)"],
        ),
        (
            "crlf lines of a block stay apart",
            "```\r\na\r\nb\r\n```",
            &["Fence(```)", "Code(a)", "Code(b)", "Fence(```)"],
        ),
        (
            "crlf and non-ASCII",
            "é *ü*\r\n```\r\n東\r\n```",
            &[
                "M(*)",
                "I(ü)",
                "M(*)",
                "Fence(```)",
                "Code(東)",
                "Fence(```)",
            ],
        ),
    ] {
        assert_eq!(classified(text, None), expected, "{case}");
    }
}

#[test]
fn lines_beyond_the_scanned_frontier_are_styled_as_nothing() {
    let text = "*a*\n```\n*b*\n```\n*c*\n*d*";
    assert_eq!(
        classified(text, Some(0)),
        Vec::<String>::new(),
        "nothing scanned"
    );
    let all = classified(text, None);
    assert_eq!(all.last().map(String::as_str), Some("M(*)"));
    assert_eq!(all.len(), 12, "{all:?}");
}

#[test]
fn emphasis_in_a_grid_table_never_crosses_a_pipe() {
    let text = "| *a | b* |\n| --- | --- |\n| **c** | `d` |\n\n*e | f*";
    assert_eq!(
        classified(text, None),
        [
            "M(**)", "S(c)", "M(**)", "C(`d`)", "M(`)", "M(`)", "M(*)", "I(e | f)", "M(*)"
        ]
    );
}

#[test]
fn a_slice_ending_inside_a_block_says_whether_the_block_goes_on() {
    let _metrics = crate::app::capacity_metrics::markdown_work_guard();
    let text = "```\na\nb\nc\n```";
    let mut buffer = BufferState::new("a.md".into(), text.into(), None);
    let mut fences = DocumentFences::start(buffer.document_mut());
    let mut job = fences
        .index_mut()
        .begin_scan(1, buffer.document().snapshot());
    while let Some(batch) = job.step(1 << 20).batch {
        fences.index_mut().apply_batch(batch);
    }
    for (case, slice, expected) in [
        (
            "goes on below",
            "a\nb",
            &[(0..3, MarkdownKind::Code), (3..3, MarkdownKind::Code)][..],
        ),
        (
            "ends with the next line, a fence",
            "a\nb\nc",
            &[(0..5, MarkdownKind::Code)][..],
        ),
    ] {
        let spans = classify(slice, fences.index(), 1, &[]);
        let spans: Vec<_> = spans
            .into_iter()
            .map(|span| (span.chars, span.kind))
            .collect();
        assert_eq!(spans, expected, "{case}");
    }
}
