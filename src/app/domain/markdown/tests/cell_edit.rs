//! The cell invariant: text written into a cell, deletions widened over
//! escapes, and the check that an edit keeps every cell boundary.
use super::support::metrics_guard;
use crate::app::domain::markdown::{
    GridRow, cell_content, cell_text, empty_row, empty_row_caret, keeps_cells, keeps_cells_by_ends,
    widen_over_escapes,
};

fn row(line: &str) -> GridRow {
    GridRow::parse(line).unwrap()
}

#[test]
fn text_for_a_cell_is_one_line_with_pipes_escaped() {
    for (text, written) in [
        ("plain", "plain"),
        ("|", "\\|"),
        ("a|b|c", "a\\|b\\|c"),
        ("a\\|b", "a\\|b"),
        ("\\\\|", "\\\\|"),
        ("one\ntwo\r\nthree\rfour", "one two three four"),
        ("\r\n|", " \\|"),
        ("é|東", "é\\|東"),
    ] {
        assert_eq!(cell_text(text), written, "{text:?}");
    }
    assert!(matches!(
        cell_text("no change"),
        std::borrow::Cow::Borrowed(_)
    ));
}

#[test]
fn deletions_take_an_escaped_pipe_whole() {
    let line = "| a\\|b | c |";
    let escape = 3; // the backslash
    for (range, widened) in [
        (escape..escape + 1, escape..escape + 2),
        (escape + 1..escape + 2, escape..escape + 2),
        (escape - 1..escape + 1, escape - 1..escape + 2),
        (escape + 1..escape + 3, escape..escape + 3),
        (escape..escape + 2, escape..escape + 2),
        (1..2, 1..2),
        (escape..escape, escape..escape),
    ] {
        assert_eq!(
            widen_over_escapes(line, range.clone()),
            widened,
            "{range:?}"
        );
    }
}

#[test]
fn an_edit_keeps_the_cells_or_is_refused() {
    let _metrics = metrics_guard();
    let padded = row("| a\\|b | x | é |");
    let unpadded = row("|c|d|");
    // (row, column, range, text, keeps)
    let cases: [(&GridRow, usize, std::ops::Range<usize>, &str, bool); 14] = [
        (&padded, 1, 9..9, "y", true),
        (&padded, 1, 9..9, "\\|", true),
        (&padded, 1, 9..9, "|", false), // not escaped: a new cell
        (&padded, 1, 9..9, "\\", true), // before a space
        (&padded, 0, 1..2, "", true),
        (&padded, 0, 3..4, "", false),  // the backslash alone
        (&padded, 0, 3..5, "", true),   // the whole escape
        (&padded, 0, 4..4, "z", false), // between the halves
        (&padded, 0, 4..4, "\\", true), // still escaped
        (&padded, 2, 14..15, "東京", true),
        (&unpadded, 0, 2..2, "\\", false), // before the closing pipe
        (&unpadded, 0, 1..2, "", true),
        (&unpadded, 1, 3..4, "a\nb", false),
        (&unpadded, 0, 1..4, "", false), // past the cell
    ];
    for (row, column, range, text, keeps) in cases {
        assert_eq!(
            keeps_cells(row, column, range.clone(), text),
            keeps,
            "{:?} column {column} {range:?} {text:?}",
            row.text()
        );
    }
}

/// Every range inside a cell of `parsed` (the row of `line`) once widened
/// over escapes, with the cell's column.
fn ranges_in_cells(parsed: &GridRow, line: &str) -> Vec<(usize, std::ops::Range<usize>)> {
    let mut ranges = Vec::new();
    for (column, cell) in parsed.cells().iter().enumerate() {
        let cell = cell.chars.clone();
        for start in cell.start..=cell.end {
            for end in start..=cell.end {
                let range = widen_over_escapes(line, start..end);
                if range.start >= cell.start && range.end <= cell.end {
                    ranges.push((column, range));
                }
            }
        }
    }
    ranges
}

/// The by-ends check agrees with parsing for text already written for a
/// cell, wherever it goes.
#[test]
fn the_by_ends_check_agrees_with_parsing() {
    let _metrics = metrics_guard();
    for line in ["| a\\|b | x |", "|c|d|", "|\\\\|x|", "| p\\q|"] {
        let parsed = row(line);
        for (column, range) in ranges_in_cells(&parsed, line) {
            for text in ["", "y", "\\", "a\\|", "\\|"] {
                let written = cell_text(text);
                let last = written.chars().last();
                assert_eq!(
                    keeps_cells_by_ends(&parsed, column, range.clone(), last),
                    keeps_cells(&parsed, column, range.clone(), &written),
                    "{line:?} {range:?} {text:?}"
                );
            }
        }
    }
}

#[test]
fn cell_content_skips_padding() {
    let padded = row("| apple pie |  | x|\t\ty\t|");
    assert_eq!(cell_content(&padded, 0), Some(2..11));
    assert_eq!(
        cell_content(&padded, 1),
        Some(14..14),
        "blank: after one space"
    );
    assert_eq!(cell_content(&padded, 2), Some(17..18));
    assert_eq!(cell_content(&padded, 3), Some(21..22));
    assert_eq!(cell_content(&row("||"), 0), Some(1..1), "empty");
    let new = row(&empty_row(3));
    assert_eq!(new.cells().len(), 3);
    for column in 0..3 {
        let content = cell_content(&new, column).unwrap();
        assert_eq!(content, empty_row_caret(column)..empty_row_caret(column));
    }
}
