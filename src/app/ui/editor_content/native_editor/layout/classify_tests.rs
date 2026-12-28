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
    let names = [
        (MarkdownKind::Heading, "H"),
        (MarkdownKind::Code, "Code"),
        (MarkdownKind::Fence, "Fence"),
        (MarkdownKind::Marker, "M"),
        (MarkdownKind::Strong, "S"),
        (MarkdownKind::Italic, "I"),
        (MarkdownKind::InlineCode, "C"),
        (MarkdownKind::Link, "L"),
    ];
    names.into_iter().find(|(of, _)| *of == kind).unwrap().1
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

/// Reproduced case: the inline budget was shared by the slice, so on dense
/// text the lower lines of a tall slice lost their styling, depending on
/// where the slice started. It is per line now.
#[test]
fn every_line_has_its_own_inline_budget() {
    let _metrics = crate::app::capacity_metrics::markdown_work_guard();
    let text = "**a** `b`\n".repeat(300);
    let mut buffer = BufferState::new("a.md".into(), text.clone(), None);
    let fences = scanned_fences(&mut buffer, None);
    let spans = classify(&text, fences.index(), 0, &[]);
    let count = |kind| spans.iter().filter(|span| span.kind == kind).count();
    assert_eq!(count(MarkdownKind::Strong), 300);
    assert_eq!(count(MarkdownKind::InlineCode), 300);
    // A line is styled the same whichever line its slice starts at.
    let line_start = |line: usize| text.lines().take(line).map(|l| l.len() + 1).sum::<usize>();
    let tail = &text[line_start(250)..];
    let from_250 = classify(tail, fences.index(), 250, &[]);
    let offset = line_start(250);
    let shifted: Vec<_> = spans
        .iter()
        .filter(|span| span.chars.start >= offset)
        .map(|span| {
            (
                span.chars.start - offset..span.chars.end - offset,
                span.kind,
            )
        })
        .collect();
    let own: Vec<_> = from_250
        .iter()
        .map(|span| (span.chars.clone(), span.kind))
        .collect();
    assert_eq!(own, shifted);
}

/// A line past the cap keeps the rest of it plain and leaves the next line
/// its whole budget.
#[test]
fn a_line_over_the_inline_cap_does_not_starve_the_next() {
    let text = format!("{}\n**ok**", "*a* ".repeat(200));
    let spans = classified(&text, None);
    let italics = spans.iter().filter(|span| span.starts_with("I(")).count();
    assert_eq!(
        italics,
        crate::app::domain::markdown::MAX_INLINE_MATCHES,
        "capped"
    );
    assert!(spans.contains(&"S(ok)".to_owned()), "{spans:?}");
}

/// Lines in list items and block quotes are styled like the top level: their
/// inline spans, and a heading from its first `#`. Fenced code in an item is
/// code, its fence lines dimmed; indented code in an item is plain.
#[test]
fn lines_in_lists_and_quotes_are_styled() {
    for (case, text, expected) in [
        (
            "inline spans in an item and a quote",
            "- **a** `b`\n> *c*",
            &[
                "M(**)", "S(a)", "M(**)", "C(`b`)", "M(`)", "M(`)", "M(*)", "I(c)", "M(*)",
            ][..],
        ),
        (
            "a heading in an item, from its `#`",
            "- # Title *x*",
            &["H(# Title *x*)", "M(*)", "I(x)", "M(*)"],
        ),
        (
            "fenced code in an item",
            "- a\n  ```\n  *b*\n  ```\n\n*c*",
            &[
                "Fence(  ```)",
                "Code(  *b*)",
                "Fence(  ```)",
                "M(*)",
                "I(c)",
                "M(*)",
            ],
        ),
        (
            "indented code in an item is plain",
            "- a\n\n      *b*\n\n  *c*",
            &["M(*)", "I(c)", "M(*)"],
        ),
    ] {
        assert_eq!(classified(text, None), expected, "{case}");
    }
}
