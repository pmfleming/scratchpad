//! Check 8: table-driven tests of the table row and delimiter classifiers.
use crate::app::domain::markdown::{ColumnAlignment, TableCell, table_delimiter, table_row};

/// Expected cells and outer pipes, or `None` for "not a row".
type RowCase<'a> = (&'a str, Option<(&'a [&'a str], bool, bool)>);

/// Cell texts, the outer pipes, and that char ranges match the bytes.
fn row(line: &str) -> Option<(Vec<&str>, bool, bool)> {
    let row = table_row(line)?;
    for cell in &row.cells {
        let text = &line[cell.bytes.clone()];
        let chars: String = line
            .chars()
            .skip(cell.chars.start)
            .take(cell.chars.len())
            .collect();
        assert_eq!(text, chars, "{line:?}: char range of {cell:?}");
    }
    Some((
        row.cells
            .iter()
            .map(|cell| &line[cell.bytes.clone()])
            .collect(),
        row.leading_pipe,
        row.trailing_pipe,
    ))
}

#[test]
fn table_rows() {
    let cases: &[RowCase] = &[
        ("| a | b |", Some((&[" a ", " b "], true, true))),
        ("|a|b|", Some((&["a", "b"], true, true))),
        ("a | b", Some((&["a ", " b"], false, false))),
        ("| a | b", Some((&[" a ", " b"], true, false))),
        ("a | b |", Some((&["a ", " b "], false, true))),
        ("| a |  ", Some((&[" a "], true, true))),
        ("   | a |", Some((&[" a "], true, true))),
        ("    | a |", None),
        ("\t| a |", None),
        // Escaped pipes belong to their cell.
        ("| a \\| b |", Some((&[" a \\| b "], true, true))),
        ("| `\\|` | x |", Some((&[" `\\|` ", " x "], true, true))),
        ("\\|", None),
        ("a \\\\| b", None),
        // Code spans do not protect pipes.
        ("| `a|b` |", Some((&[" `a", "b` "], true, true))),
        // Empty cells.
        ("||", Some((&[""], true, true))),
        ("| | |", Some((&[" ", " "], true, true))),
        ("|||", Some((&["", ""], true, true))),
        ("|", Some((&[""], true, false))),
        // Line endings.
        ("| a |\n", Some((&[" a "], true, true))),
        ("| a |\r\n", Some((&[" a "], true, true))),
        ("| a | b\r\n", Some((&[" a ", " b"], true, false))),
        // Tabs inside cells.
        ("|\ta\t|\tb|", Some((&["\ta\t", "\tb"], true, true))),
        // Non-ASCII text: byte and char ranges differ.
        ("|é|ü|", Some((&["é", "ü"], true, true))),
        (
            "| 東京 | Zürich |",
            Some((&[" 東京 ", " Zürich "], true, true)),
        ),
        ("no pipes here", None),
        ("", None),
        ("   ", None),
    ];
    for (line, expected) in cases {
        let expected =
            expected.map(|(cells, leading, trailing)| (cells.to_vec(), leading, trailing));
        assert_eq!(row(line), expected, "{line:?}");
    }
}

#[test]
fn cell_ranges_are_bytes_and_chars() {
    let row = table_row("|é|東京|").unwrap();
    assert_eq!(
        row.cells,
        vec![
            TableCell {
                bytes: 1..3,
                chars: 1..2
            },
            TableCell {
                bytes: 4..10,
                chars: 3..5
            },
        ]
    );
    assert!(row.has_outer_pipes());
    assert!(!table_row("a | b").unwrap().has_outer_pipes());
}

#[test]
fn delimiter_rows() {
    use ColumnAlignment::{Center, Default, Left, Right};
    let cases: &[(&str, Option<&[ColumnAlignment]>)] = &[
        ("|---|:--|:-:|--:|", Some(&[Default, Left, Center, Right])),
        ("| --- | :---: |", Some(&[Default, Center])),
        ("|:-|", Some(&[Left])),
        ("|-|", Some(&[Default])),
        ("---|---", Some(&[Default, Default])),
        ("| --- |   ", Some(&[Default])),
        ("|\t---\t|", Some(&[Default])),
        ("|---|\r\n", Some(&[Default])),
        ("   |---|", Some(&[Default])),
        ("| :: |", None),
        ("| : |", None),
        ("| - - |", None),
        ("| a |", None),
        ("| --- | a |", None),
        ("||", None),
        ("---", None),
        ("    |---|", None),
        ("|-\\|-|", None),
    ];
    for (line, expected) in cases {
        let alignments = table_delimiter(line).map(|delimiter| delimiter.alignments);
        assert_eq!(alignments.as_deref(), *expected, "{line:?}");
    }
    let delimiter = table_delimiter("| :-- | --: |").unwrap();
    assert_eq!(delimiter.row.cells.len(), 2);
    assert!(delimiter.row.has_outer_pipes());
}
