//! Fence state where container blocks, HTML blocks or lone carriage returns
//! decide what is a fence line: proven where it can be, `Unknown` (plain
//! text) everywhere else, never `Outside` inside code (see `fence_machine`).
use super::support::{metrics_guard, reference_states, scanned, states};
use crate::app::domain::markdown::FenceState;

/// One letter per line: `O`utside, `I`nside a top-level fence, `U`nknown.
fn letters(text: &str) -> String {
    let (index, _) = scanned(text);
    let lines = text.split('\n').count();
    let found = states(&index, lines);
    assert_eq!(found, reference_states(text), "index and reference agree");
    found
        .iter()
        .map(|state| match state {
            FenceState::Outside => 'O',
            FenceState::Inside { .. } => 'I',
            FenceState::Unknown => 'U',
        })
        .collect()
}

fn check(lines: &[(&str, char)]) {
    let text: Vec<&str> = lines.iter().map(|(line, _)| *line).collect();
    let text = text.join("\n");
    let expected: String = lines.iter().map(|(_, state)| *state).collect();
    assert_eq!(letters(&text), expected, "{text:?}");
}

/// Reproduced case: a fence opened on a list item's marker line and closed
/// on an indented line, then a top-level fence holding a pipe table. The
/// table is code; before, the closer was taken for an opener and the table
/// for text outside any fence.
#[test]
fn a_fence_opened_on_a_list_marker_line_keeps_the_table_after_it_in_code() {
    let _metrics = metrics_guard();
    check(&[
        ("Intro", 'O'),
        ("", 'O'),
        ("- ```", 'U'),
        ("  # not a heading: code in the item", 'U'),
        ("  ```", 'U'),
        ("", 'U'),
        ("```", 'I'),
        ("| a | b |", 'I'),
        ("|---|---|", 'I'),
        ("| c | d |", 'I'),
        ("```", 'I'),
        ("", 'O'),
        ("# After", 'O'),
    ]);
}

/// Reproduced case: a lone carriage return between prose and a fence
/// opener. Markdown breaks the line there; the editor does not, so nothing
/// after it can be proven.
#[test]
fn a_lone_carriage_return_makes_the_rest_unknown() {
    let _metrics = metrics_guard();
    check(&[
        ("Intro\r```", 'U'),
        ("", 'U'),
        ("| a | b |", 'U'),
        ("|---|---|", 'U'),
        ("| c | d |", 'U'),
        ("", 'U'),
        ("```", 'U'),
        ("# After", 'U'),
    ]);
    // A CR that ends its line (CRLF) is ordinary.
    check(&[
        ("# a\r", 'O'),
        ("```\r", 'I'),
        ("x\r", 'I'),
        ("```\r", 'I'),
        ("", 'O'),
    ]);
}

/// The common case: code in a numbered step, indented to the item's
/// content. It is proven to belong to the item, and the document after the
/// list is known again.
#[test]
fn code_in_a_list_item_is_contained_and_the_list_ends_provably() {
    let _metrics = metrics_guard();
    check(&[
        ("1. Install:", 'U'),
        ("", 'U'),
        ("   ```sh", 'U'),
        ("   # a comment, not a heading", 'U'),
        ("   ```", 'U'),
        ("", 'U'),
        ("2. Run it.", 'U'),
        ("", 'U'),
        ("## Next", 'O'),
        ("", 'O'),
        ("| a | b |", 'O'),
    ]);
}

/// Leaving a container: a heading or fence at column 0 ends it at once (it
/// cannot continue a paragraph lazily); text at column 0 does only after a
/// blank line.
#[test]
fn a_container_ends_at_an_unindented_line_that_cannot_continue_it() {
    let _metrics = metrics_guard();
    check(&[
        ("- item", 'U'),
        ("lazy continuation", 'U'),
        ("```", 'I'),
        ("- code", 'I'),
        ("```", 'I'),
        ("> quote", 'U'),
        ("", 'U'),
        ("text", 'O'),
    ]);
    // A heading at column 0 right after a list item is not proven.
    check(&[
        ("- item", 'U'),
        ("# Heading", 'U'),
        ("", 'U'),
        ("# Heading", 'O'),
    ]);
}

/// A fence line indented one to three columns where no list item is known
/// to be open could be top-level or contained: the state is lost.
#[test]
fn an_ambiguous_indented_fence_loses_the_state() {
    let _metrics = metrics_guard();
    check(&[
        ("> quote", 'U'),
        ("  ```", 'U'),
        ("", 'U'),
        ("text", 'U'),
        ("# h", 'U'),
    ]);
    // An ordered list starting at 2 may be paragraph text: its column is
    // not relied on.
    check(&[("2. x", 'U'), ("   ```", 'U'), ("", 'U'), ("# h", 'U')]);
    // Four columns are never a top-level fence line.
    check(&[("> quote", 'U'), ("    ```", 'U'), ("", 'U'), ("# h", 'O')]);
}

/// A contained fenced block ends where its item does: at a less indented
/// line, after which a fence line at column 0 opens a top-level block.
#[test]
fn a_contained_fence_ends_with_its_item() {
    let _metrics = metrics_guard();
    check(&[
        ("- item", 'U'),
        ("  ```", 'U'),
        ("  code", 'U'),
        ("end of the item", 'O'),
        ("```", 'I'),
        ("| a | b |", 'I'),
        ("```", 'I'),
        ("", 'O'),
    ]);
}

/// HTML blocks: their lines are not Markdown until a blank line; a raw block
/// (`<pre>`, a comment over several lines) ends at a marker the scanner does
/// not look for. A comment that ends on its line changes nothing.
#[test]
fn html_blocks_are_unknown_until_they_provably_end() {
    let _metrics = metrics_guard();
    check(&[
        ("<p align=\"center\">", 'U'),
        ("  <img src=\"x.png\">", 'U'),
        ("</p>", 'U'),
        ("", 'O'),
        ("# Title", 'O'),
        ("<!-- a note -->", 'O'),
        ("# Still known", 'O'),
    ]);
    check(&[("<div>", 'U'), ("```", 'U'), ("</div>", 'U'), ("", 'U')]);
    check(&[("<pre>", 'U'), ("", 'U'), ("# h", 'U')]);
    check(&[("<!--", 'U'), ("", 'U'), ("-->", 'U'), ("# h", 'U')]);
}

/// Inside a top-level fenced block, container and HTML lines are code.
#[test]
fn inside_a_fence_everything_is_code() {
    let _metrics = metrics_guard();
    check(&[
        ("```", 'I'),
        ("- ```", 'I'),
        ("> x", 'I'),
        ("<pre>", 'I'),
        ("```", 'I'),
        ("# h", 'O'),
    ]);
}

/// The index stores an entry as its line and the state after it: 16 bytes,
/// whatever the machine tracks.
#[test]
fn an_index_entry_is_stored_in_16_bytes() {
    assert_eq!(
        crate::app::domain::markdown::fence_index::STORED_ENTRY_BYTES,
        16
    );
}
