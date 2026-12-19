//! The inline scanner: code spans and emphasis on one line, and the fence
//! lines the index tells from the code between them.
use super::support::{metrics_guard, scanned};
use crate::app::domain::markdown::{InlineKind, InlineSpans};

/// The spans of `line`, by start (the longer first), as `K(text)`: `M`
/// marker, `C` code span, `S` strong, `I` italic.
fn spans(line: &str, matches: usize) -> String {
    let mut found = InlineSpans::with_capacity(matches);
    found.scan(line, 0);
    let mut spans = found.spans;
    spans.sort_by_key(|span| (span.bytes.start, std::cmp::Reverse(span.bytes.end)));
    spans
        .iter()
        .map(|span| {
            let kind = match span.kind {
                InlineKind::Marker => 'M',
                InlineKind::Code => 'C',
                InlineKind::Strong => 'S',
                InlineKind::Italic => 'I',
            };
            format!("{kind}({})", &line[span.bytes.clone()])
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn emphasis_and_code_spans_follow_commonmark_on_one_line() {
    for (line, expected) in [
        ("*a*", "M(*) I(a) M(*)"),
        ("_a_", "M(_) I(a) M(_)"),
        ("**a**", "M(**) S(a) M(**)"),
        ("__a__", "M(__) S(a) M(__)"),
        ("***a***", "M(*) I(**a**) M(**) S(a) M(**) M(*)"),
        ("**a *b* c**", "M(**) S(a *b* c) M(*) I(b) M(*) M(**)"),
        (
            "*foo**bar**baz*",
            "M(*) I(foo**bar**baz) M(**) S(bar) M(**) M(*)",
        ),
        ("*a* b *c*", "M(*) I(a) M(*) M(*) I(c) M(*)"),
        ("a*b*c", "M(*) I(b) M(*)"),
        ("é *ü* 東", "M(*) I(ü) M(*)"),
        ("# Title *x*", "M(*) I(x) M(*)"),
        ("`*a*`", "C(`*a*`) M(`) M(`)"),
        ("``a`b``", "C(``a`b``) M(``) M(``)"),
        ("*a `*` b*", "M(*) I(a `*` b) C(`*`) M(`) M(`) M(*)"),
        ("*a _b* c_", "M(*) I(a _b) M(*)"),
        ("\\\\*a*", "M(*) I(a) M(*)"),
    ] {
        assert_eq!(spans(line, usize::MAX), expected, "{line:?}");
    }
}

#[test]
fn ambiguous_unmatched_and_escaped_runs_stay_literal() {
    for line in [
        "snake_case_word",
        "2 * 3 * 4",
        "\\*a\\*",
        "**a",
        "** a **",
        "a_b_c",
        "****",
        "* list item",
        "* * *",
        "`a",
        "``a`",
        "\\`a`",
        "plain text, no markers",
    ] {
        assert_eq!(spans(line, usize::MAX), "", "{line:?}");
    }
}

#[test]
fn caps_leave_the_rest_literal() {
    for (case, line, matches, expected) in [
        (
            "match budget",
            "*a* *b* *c*",
            2,
            "M(*) I(a) M(*) M(*) I(b) M(*)",
        ),
        ("no budget", "*a*", 0, ""),
        (
            "backtick run longer than the cap",
            &format!("{0}a{0}", "`".repeat(33)),
            usize::MAX,
            "",
        ),
    ] {
        assert_eq!(spans(line, matches), expected, "{case}");
    }
    // Openers past the nesting cap: the rest of the line is literal, so
    // the closers at the end find only the openers that were kept.
    let line = format!("{}a{}", "*b ".repeat(40), " c*".repeat(40));
    let mut found = InlineSpans::default();
    found.scan(&line, 0);
    let italics = found
        .spans
        .iter()
        .filter(|span| span.kind == InlineKind::Italic)
        .count();
    assert_eq!(italics, 0, "nesting cap");
}

#[test]
fn hostile_lines_scan_in_linear_time() {
    let _metrics = metrics_guard();
    for (case, line) in [
        (
            "backtick runs of every length, none closed",
            (1..=40)
                .map(|n| "`".repeat(n) + "x")
                .collect::<String>()
                .repeat(400),
        ),
        ("unclosed openers", "*a ".repeat(60_000)),
        ("unopened closers", "a* ".repeat(60_000)),
        ("underscores in words", "a_b ".repeat(60_000)),
    ] {
        let started = std::time::Instant::now();
        let mut found = InlineSpans::default();
        found.scan(&line, 0);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "{case}: {:?}",
            started.elapsed()
        );
    }
}

#[test]
fn spans_are_offset_by_the_scanned_text_s_place_in_its_line() {
    let line = "| *a* | `b` |";
    let mut found = InlineSpans::default();
    found.scan(&line[2..5], 2);
    found.scan(&line[8..11], 8);
    let texts: Vec<&str> = found
        .spans
        .iter()
        .map(|span| &line[span.bytes.clone()])
        .collect();
    assert_eq!(texts, ["*", "*", "a", "`", "`", "`b`"]);
}

#[test]
fn the_index_tells_fence_lines_from_the_code_between_them() {
    let _metrics = metrics_guard();
    for (case, text, expected) in [
        (
            "open, body, close",
            "a\n```rust\ncode\n\n```\nb",
            [false, true, false, false, true, false].as_slice(),
        ),
        (
            "adjacent blocks",
            "```\nx\n```\n~~~\ny\n~~~",
            &[true, false, true, true, false, true],
        ),
        ("unclosed at the end", "```\nx\n``", &[true, false, false]),
        (
            "a longer closing fence",
            "```\nx\n````",
            &[true, false, true],
        ),
        ("no fence", "# a\n*b*", &[false, false]),
    ] {
        let (index, _) = scanned(text);
        let fence_lines: Vec<bool> = index
            .line_states(0..expected.len())
            .map(|(_, fence_line)| fence_line)
            .collect();
        assert_eq!(fence_lines, expected, "{case}");
        let from_two: Vec<bool> = index
            .line_states(2..expected.len())
            .map(|(_, fence_line)| fence_line)
            .collect();
        assert_eq!(from_two, expected[2..], "{case}, from line 2");
    }
}
