//! Fence state where container blocks, HTML blocks or lone carriage returns
//! decide what is a fence line: proven where it can be, `Unknown` (plain
//! text) everywhere else, never `Outside` inside code (see `fence_machine`).
use super::support::{metrics_guard, reference_states, scanned, states};
use crate::app::domain::markdown::FenceState;

/// One letter per line: `O`utside, `P`rose in a container (`H` a heading
/// there), `I`nside a fence, `U`nknown.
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
            FenceState::Contained { heading: false } => 'P',
            FenceState::Contained { heading: true } => 'H',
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
        ("- ```", 'I'),
        ("  # not a heading: code in the item", 'I'),
        ("  ```", 'I'),
        ("", 'P'),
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
        ("1. Install:", 'P'),
        ("", 'P'),
        ("   ```sh", 'I'),
        ("   # a comment, not a heading", 'I'),
        ("   ```", 'I'),
        ("", 'P'),
        ("2. Run it.", 'P'),
        ("", 'P'),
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
        ("- item", 'P'),
        ("lazy continuation", 'P'),
        ("```", 'I'),
        ("- code", 'I'),
        ("```", 'I'),
        ("> quote", 'P'),
        ("", 'P'),
        ("text", 'O'),
    ]);
    // Reproduced case: a heading right after a list item was left plain.
    check(&[
        ("- item", 'P'),
        ("# Heading", 'O'),
        ("", 'O'),
        ("# Heading", 'O'),
    ]);
}

/// A block quote ends where no `>` continues it, so a fence after it is at
/// the top level; an item's fence is placed by the item's column, even for
/// a list that starts at 2. Four columns are never a fence line.
#[test]
fn a_fence_after_a_container_is_placed_by_the_container() {
    let _metrics = metrics_guard();
    check(&[
        ("> quote", 'P'),
        ("  ```", 'I'),
        ("", 'I'),
        ("text", 'I'),
        ("# h", 'I'),
    ]);
    check(&[("2. x", 'P'), ("   ```", 'I'), ("", 'I'), ("# h", 'O')]);
    check(&[("> quote", 'P'), ("    ```", 'P'), ("", 'P'), ("# h", 'O')]);
}

/// Where a paragraph may or may not be open (a line of `=` may underline
/// it, or not), a fence that would be top-level in one reading and in an
/// item in the other cannot be placed: the state is lost.
#[test]
fn a_fence_that_cannot_be_placed_loses_the_state() {
    let _metrics = metrics_guard();
    check(&[
        ("a", 'O'),
        ("===", 'O'),
        ("2. x", 'U'),
        ("   ```", 'U'),
        ("   c", 'U'),
        ("   ```", 'U'),
        ("", 'U'),
        ("# h", 'U'),
    ]);
}

/// A contained fenced block ends where its item does: at a less indented
/// line, after which a fence line at column 0 opens a top-level block.
#[test]
fn a_contained_fence_ends_with_its_item() {
    let _metrics = metrics_guard();
    check(&[
        ("- item", 'P'),
        ("  ```", 'I'),
        ("  code", 'I'),
        ("end of the item", 'O'),
        ("```", 'I'),
        ("| a | b |", 'I'),
        ("```", 'I'),
        ("", 'O'),
    ]);
}

/// HTML blocks: their lines are not Markdown until the block ends, at a
/// blank line or at its end marker; a block that starts and ends on one line
/// changes nothing.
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
    // A block tag ends at a blank line, a fence in it included; a raw block
    // (`<pre>`, a comment) at its end marker, the line holding it included.
    check(&[("<div>", 'U'), ("```", 'U'), ("</div>", 'U'), ("", 'O')]);
    check(&[("<pre>", 'U'), ("", 'U'), ("# h", 'U')]);
    check(&[("<!--", 'U'), ("", 'U'), ("-->", 'U'), ("# h", 'O')]);
    check(&[
        ("<pre>x</pre>", 'O'),
        ("# h", 'O'),
        ("<?xml ?>", 'O'),
        ("<!DOCTYPE x>", 'O'),
    ]);
    // Text that starts with `<` but is no HTML block.
    check(&[("<https://a.b>", 'O'), ("< 5 ms", 'O'), ("```", 'I')]);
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

/// The machine the scan carries and the index stores is 8 bytes.
#[test]
fn the_fence_machine_is_8_bytes() {
    assert_eq!(
        std::mem::size_of::<crate::app::domain::markdown::fence_machine::FenceMachine>(),
        8
    );
}
