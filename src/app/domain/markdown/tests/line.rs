//! Check 8: table-driven tests of the heading and fence classifiers.
use crate::app::domain::markdown::{FenceChar, FenceMarker, fence_marker, heading_level};

#[test]
fn heading_levels() {
    let cases: &[(&str, Option<u8>)] = &[
        ("# a", Some(1)),
        ("## a", Some(2)),
        ("###### a", Some(6)),
        ("####### a", None),
        ("#", Some(1)),
        ("######", Some(6)),
        ("#\n", Some(1)),
        ("#\r\n", Some(1)),
        ("## a\r\n", Some(2)),
        ("#\ta", Some(1)),
        ("#a", None),
        ("#5 bolt", None),
        ("#hashtag", None),
        (" # a", Some(1)),
        ("   ### a", Some(3)),
        ("    # a", None),
        ("\t# a", None),
        ("## é ü", Some(2)),
        ("#é", None),
        ("#\u{a0}a", None),
        ("# 東京", Some(1)),
        ("", None),
        ("a # b", None),
        ("\\# a", None),
        ("#\r", Some(1)),
    ];
    for (line, expected) in cases {
        assert_eq!(heading_level(line), *expected, "{line:?}");
    }
}

fn marker(marker: FenceChar, length: usize, can_close: bool) -> FenceMarker {
    FenceMarker {
        marker,
        length,
        can_close,
    }
}

#[test]
fn fence_markers_and_lengths() {
    use FenceChar::{Backtick as B, Tilde as T};
    let cases: &[(&str, Option<FenceMarker>)] = &[
        ("```", Some(marker(B, 3, true))),
        ("````", Some(marker(B, 4, true))),
        ("`````````", Some(marker(B, 9, true))),
        ("``", None),
        ("`", None),
        ("~~~", Some(marker(T, 3, true))),
        ("~~~~~", Some(marker(T, 5, true))),
        ("~~", None),
        ("```rust", Some(marker(B, 3, false))),
        ("``` rust ", Some(marker(B, 3, false))),
        ("````md title=\"x\"", Some(marker(B, 4, false))),
        ("```   ", Some(marker(B, 3, true))),
        ("```\t", Some(marker(B, 3, true))),
        // Line endings.
        ("```\n", Some(marker(B, 3, true))),
        ("```\r\n", Some(marker(B, 3, true))),
        ("```\r", Some(marker(B, 3, true))),
        ("~~~ \r\n", Some(marker(T, 3, true))),
        ("```js\r\n", Some(marker(B, 3, false))),
        // Indentation: up to three spaces; a tab or a fourth space is code.
        (" ```", Some(marker(B, 3, true))),
        ("   ```", Some(marker(B, 3, true))),
        ("    ```", None),
        ("\t```", None),
        ("  \t```", None),
        // A backtick fence's info string may not contain a backtick.
        ("```a`b", None),
        ("``` ```", None),
        ("``` `", None),
        // A tilde fence's may.
        ("~~~a`b", Some(marker(T, 3, false))),
        ("~~~ ~~~", Some(marker(T, 3, false))),
        // Mixed runs are not fences.
        ("`~~", None),
        ("~~`", None),
        ("``~", None),
        // Non-ASCII info strings.
        ("``` é", Some(marker(B, 3, false))),
        ("```東京", Some(marker(B, 3, false))),
        ("~~~~ ü", Some(marker(T, 4, false))),
        // Not at the start of the line.
        ("a```", None),
        ("é```", None),
        ("", None),
    ];
    for (line, expected) in cases {
        assert_eq!(fence_marker(line), *expected, "{line:?}");
    }
}

#[test]
fn closing_needs_same_character_and_no_shorter_run() {
    let closer = |line| fence_marker(line).unwrap();
    assert!(closer("```").closes(FenceChar::Backtick, 3));
    assert!(closer("`````").closes(FenceChar::Backtick, 4));
    assert!(!closer("```").closes(FenceChar::Backtick, 4));
    assert!(!closer("```").closes(FenceChar::Tilde, 3));
    assert!(!closer("~~~").closes(FenceChar::Backtick, 3));
    assert!(!closer("```js").closes(FenceChar::Backtick, 3));
    assert!(closer("   ```  \r").closes(FenceChar::Backtick, 3));
    assert_eq!(FenceChar::Backtick.as_char(), '`');
    assert_eq!(FenceChar::Tilde.as_char(), '~');
}

#[test]
fn only_the_first_line_of_the_argument_is_classified() {
    assert_eq!(heading_level("text\n# heading"), None);
    assert_eq!(fence_marker("text\n```"), None);
    assert_eq!(heading_level("# heading\ntext"), Some(1));
}
