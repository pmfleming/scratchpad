//! The inline scanner: code spans and emphasis on one line, and the fence
//! lines the index tells from the code between them.
use super::support::{metrics_guard, scanned};
use crate::app::domain::markdown::{InlineKind, InlineSpans, address_at, links_in};

/// The spans of `line`, by start (the longer first), as `K(text)`: `M`
/// marker, `C` code span, `S` strong, `I` italic, `L` link.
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
                InlineKind::Link => 'L',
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
fn links_are_found_with_nothing_in_their_addresses() {
    for (line, expected) in [
        ("a [b c](d) e", "M([) L(b c) M(](d))"),
        (
            "[a](https://b/_c_/*d*)",
            "M([) L(a) M(](https://b/_c_/*d*))",
        ),
        ("[a](b (c)) d)", "M([) L(a) M(](b (c)))"),
        ("[a](b(c)d) e)", "M([) L(a) M(](b(c)d))"),
        ("[a](<b c>)", "M([) L(a) M(](<b c>))"),
        ("[a](b \"c)\") d", "M([) L(a) M(](b \"c)\"))"),
        ("[a [b] c](d)", "M([) L(a [b] c) M(](d))"),
        ("[a [b](c) d](e)", "M([) L(b) M(](c))"),
        ("[](a)", "M([]() L(a) M())"),
        ("![a](b.png)", "M([) L(a) M(](b.png))"),
        ("[![a](b)](c)", "M([) L(![a](b)) M([) L(a) M(](b)) M(](c))"),
        ("**[a](b)**", "M(**) S([a](b)) M([) L(a) M(](b)) M(**)"),
        ("[a *b* c](d)", "M([) L(a *b* c) M(*) I(b) M(*) M(](d))"),
        ("[a *b](c) d*", "M([) L(a *b) M(](c))"),
        ("[`]`](a)", "M([) C(`]`) L(`]`) M(`) M(`) M(](a))"),
        ("<https://a.b/_c_>", "M(<) L(https://a.b/_c_) M(>)"),
        ("see https://a.b/_c_/d.", "L(https://a.b/_c_/d)"),
        ("(HTTP://a.b/c_(d))", "L(HTTP://a.b/c_(d))"),
        (
            "**https://a.b**",
            "M(**) L(https://a.b) S(https://a.b) M(**)",
        ),
        ("見https://a.b/c。次", "L(https://a.b/c)"),
        ("to mailto:me@a.b, now", "L(mailto:me@a.b)"),
        (
            "[https://a.b](c)",
            "M([) L(https://a.b) L(https://a.b) M(](c))",
        ),
    ] {
        assert_eq!(spans(line, usize::MAX), expected, "{line:?}");
    }
    for line in [
        "[a] (b)",
        "[a][b]",
        "[a](b c)",
        "[a](b",
        "[a](b \"c)",
        "\\[a](b)",
        "[a\\](b)",
        "a](b)",
        "- [x] done",
        "`[a](b)`",
        "https://",
        "xhttps://a.b",
        "http//a.b",
        "note: a//b",
        "mailto:me",
        "<b>",
        "a::b",
    ] {
        assert_eq!(links_in(line), [], "{line:?}");
    }
}

#[test]
fn a_link_leads_to_its_address() {
    for (line, needle, address) in [
        ("a [b](https://c/d) e", "b", Some("https://c/d")),
        ("a [b](https://c/d) e", "/d", Some("https://c/d")),
        ("a [b](https://c/d) e", " e", None),
        ("a [b](c\\_d) e", "b", Some("c_d")),
        ("[![a](b)](c)", "a", Some("c")),
        ("[a]()", "a", None),
        ("é https://b.c.", "b", Some("https://b.c")),
    ] {
        let at = line.find(needle).unwrap();
        assert_eq!(address_at(line, at).as_deref(), address, "{line:?}");
    }
}

#[test]
fn text_built_to_be_slow_to_scan_for_links_is_not() {
    let start = std::time::Instant::now();
    for part in [
        "[",
        "]",
        "](",
        "[a](",
        "[a](b ",
        "[a](\"",
        "[a](<",
        "<",
        "<https://",
        "https://",
        "[a](b \"",
        "![",
        "[*",
        "http://a(",
        "mailto:",
        "https://?",
    ] {
        links_in(&format!("{} [a](b)", part.repeat(200_000 / part.len())));
    }
    assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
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
