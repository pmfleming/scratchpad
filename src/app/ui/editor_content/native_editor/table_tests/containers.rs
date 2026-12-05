//! A pipe table that a Markdown renderer shows as code is never an editable
//! grid, also when container blocks or a lone carriage return decide where
//! the code is: a typed pipe is plain text there, not an escaped cell pipe.
use super::support::{Ed, cells, metrics_guard};

/// A fence opened on a list item's marker line, closed on an indented line,
/// then a top-level fence holding the table.
const LIST_FENCE: &str =
    "Intro\n\n- ```\n  code\n  ```\n\n```\n\n| a | b |\n|---|---|\n| c | d |\n\n```\n\nAfter\n";
/// A lone carriage return between the prose and the fence opener.
const LONE_CR: &str = "Intro\r```\n\n| a | b |\n|---|---|\n| c | d |\n\n```\n\nAfter\n";

#[test]
fn a_table_in_code_after_a_list_item_fence_is_not_a_grid() {
    let _metrics = metrics_guard();
    for (name, text, header) in [("list fence", LIST_FENCE, 8), ("lone CR", LONE_CR, 3)] {
        for mut ed in [Ed::new(text, true), Ed::stored(text, true)] {
            ed.settle();
            assert!(ed.parts().is_none(), "{name}: no grid");
            let cell = cells(text, header)[0].clone();
            ed.caret_at(cell.start + 2);
            ed.type_text("|");
            let mut expected = text.to_owned();
            let at = text.char_indices().nth(cell.start + 2).unwrap().0;
            expected.insert(at, '|');
            assert_eq!(ed.text(), expected, "{name}: typed as plain text");
        }
    }
}
