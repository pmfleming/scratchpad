//! Row and column commands: the exact text each leaves, where the caret
//! goes, and when a command is available.
use super::support::metrics_guard;
use crate::app::domain::markdown::{
    CellIndex, CommandTarget, GridTable, MAX_TABLE_BYTES, MAX_TABLE_ROWS, TableCommand,
};

use TableCommand::{
    DeleteColumn, DeleteRow, InsertColumnLeft, InsertColumnRight, InsertRowAbove, InsertRowBelow,
};

const CARET: char = '‸';
const TABLE: &str = "| A | B |\n|---|---|\n| a1 | b1 |\n| a2 | b2 |\n";

fn table(text: &str) -> GridTable {
    let lines: Vec<&str> = text.split_terminator('\n').collect();
    GridTable::from_lines(0, &lines, text.ends_with('\n'))
        .unwrap_or_else(|| panic!("a grid: {text:?}"))
}

fn target<'a>(table: &'a GridTable, text: &str, row: usize, column: usize) -> CommandTarget<'a> {
    CommandTarget {
        table,
        terminated: text.ends_with('\n'),
        cell: CellIndex { row, column },
    }
}

/// The table text after `command` on cell (`row`, `column`), with [`CARET`]
/// where the caret goes; `None` if the command is not available there.
/// Checks that the edit's ranges ascend without overlapping and that the
/// result is a grid with every row's cells.
fn run(text: &str, row: usize, column: usize, command: TableCommand) -> Option<String> {
    let grid = table(text);
    let target = target(&grid, text, row, column);
    let available = TableCommand::available(&target).contains(command);
    let edit = command.edit(&target);
    assert_eq!(edit.is_some(), available, "{command:?} on {text:?}");
    let edit = edit?;
    let mut previous_end = 0;
    let mut chars: Vec<char> = text.chars().collect();
    for (range, _) in &edit.replacements {
        assert!(range.start >= previous_end && range.end <= chars.len());
        previous_end = range.end;
    }
    for (range, inserted) in edit.replacements.iter().rev() {
        chars.splice(range.clone(), inserted.chars());
    }
    let after: String = chars.iter().collect();
    let edited = table(&after);
    assert_eq!(after.ends_with('\n'), text.ends_with('\n'));
    assert!(
        edited
            .rows()
            .iter()
            .all(|row| row.cells().len() == edited.columns())
    );
    chars.insert(edit.caret, CARET);
    Some(chars.into_iter().collect())
}

#[test]
fn row_commands_at_the_table_edges() {
    let _metrics = metrics_guard();
    for (row, column, command, expected) in [
        (
            2,
            1,
            InsertRowAbove,
            "| A | B |\n|---|---|\n|  | ‸ |\n| a1 | b1 |\n| a2 | b2 |\n",
        ),
        (
            3,
            0,
            InsertRowAbove,
            "| A | B |\n|---|---|\n| a1 | b1 |\n| ‸ |  |\n| a2 | b2 |\n",
        ),
        (
            0,
            1,
            InsertRowBelow,
            "| A | B |\n|---|---|\n|  | ‸ |\n| a1 | b1 |\n| a2 | b2 |\n",
        ),
        (
            3,
            0,
            InsertRowBelow,
            "| A | B |\n|---|---|\n| a1 | b1 |\n| a2 | b2 |\n| ‸ |  |\n",
        ),
        (2, 0, DeleteRow, "| A | B |\n|---|---|\n| a2‸ | b2 |\n"),
        (3, 1, DeleteRow, "| A | B |\n|---|---|\n| a1 | b1‸ |\n"),
    ] {
        assert_eq!(
            run(TABLE, row, column, command).as_deref(),
            Some(expected),
            "{command:?} at ({row}, {column})"
        );
    }
    assert_eq!(
        run("| A |\n|---|\n| a |\n", 2, 0, DeleteRow).as_deref(),
        Some("| A‸ |\n|---|\n"),
        "the last body row leaves a header-only grid"
    );
}

#[test]
fn row_commands_keep_crlf_and_an_unterminated_last_row() {
    let _metrics = metrics_guard();
    let crlf = "| A | B |\r\n|---|---|\r\n| a1 | b1 |\r\n";
    let unterminated = "| A | B |\n|---|---|\n| a1 | b1 |\n| a2 | b2 |";
    let crlf_unterminated = "| A | B |\r\n|---|---|\r\n| a1 | b1 |";
    for (text, row, column, command, expected) in [
        (
            crlf,
            2,
            0,
            InsertRowBelow,
            "| A | B |\r\n|---|---|\r\n| a1 | b1 |\r\n| ‸ |  |\r\n",
        ),
        (
            crlf,
            2,
            0,
            InsertRowAbove,
            "| A | B |\r\n|---|---|\r\n| ‸ |  |\r\n| a1 | b1 |\r\n",
        ),
        (crlf, 2, 0, DeleteRow, "| A‸ | B |\r\n|---|---|\r\n"),
        (
            unterminated,
            3,
            0,
            InsertRowBelow,
            "| A | B |\n|---|---|\n| a1 | b1 |\n| a2 | b2 |\n| ‸ |  |",
        ),
        (
            unterminated,
            3,
            0,
            DeleteRow,
            "| A | B |\n|---|---|\n| a1‸ | b1 |",
        ),
        (
            unterminated,
            2,
            1,
            DeleteRow,
            "| A | B |\n|---|---|\n| a2 | b2‸ |",
        ),
        (
            crlf_unterminated,
            2,
            1,
            InsertRowBelow,
            "| A | B |\r\n|---|---|\r\n| a1 | b1 |\r\n|  | ‸ |",
        ),
        (
            crlf_unterminated,
            2,
            0,
            DeleteRow,
            "| A‸ | B |\r\n|---|---|",
        ),
    ] {
        assert_eq!(
            run(text, row, column, command).as_deref(),
            Some(expected),
            "{command:?} at ({row}, {column}) of {text:?}"
        );
    }
}

#[test]
fn column_commands_at_the_table_edges() {
    let _metrics = metrics_guard();
    for (row, column, command, expected) in [
        (
            2,
            0,
            InsertColumnLeft,
            "|  | A | B |\n|---|---|---|\n| ‸ | a1 | b1 |\n|  | a2 | b2 |\n",
        ),
        (
            0,
            0,
            InsertColumnLeft,
            "| ‸ | A | B |\n|---|---|---|\n|  | a1 | b1 |\n|  | a2 | b2 |\n",
        ),
        (
            0,
            1,
            InsertColumnRight,
            "| A | B | ‸ |\n|---|---|---|\n| a1 | b1 |  |\n| a2 | b2 |  |\n",
        ),
        (
            3,
            1,
            InsertColumnRight,
            "| A | B |  |\n|---|---|---|\n| a1 | b1 |  |\n| a2 | b2 | ‸ |\n",
        ),
        (2, 0, DeleteColumn, "| B |\n|---|\n| b1‸ |\n| b2 |\n"),
        (3, 1, DeleteColumn, "| A |\n|---|\n| a1 |\n| a2‸ |\n"),
        (0, 1, DeleteColumn, "| A‸ |\n|---|\n| a1 |\n| a2 |\n"),
    ] {
        assert_eq!(
            run(TABLE, row, column, command).as_deref(),
            Some(expected),
            "{command:?} at ({row}, {column})"
        );
    }
}

#[test]
fn a_new_delimiter_cell_is_spaced_like_its_neighbour() {
    let _metrics = metrics_guard();
    let spaced = "| A | B |\n| --- | :-: |\n| a | b |\n";
    let expected = "| A |  | B |\n| --- | --- | :-: |\n| a | ‸ | b |\n";
    assert_eq!(
        run(spaced, 2, 0, InsertColumnRight).as_deref(),
        Some(expected)
    );
    assert_eq!(
        run(spaced, 2, 1, InsertColumnLeft).as_deref(),
        Some(expected)
    );
    let one_sided = "| A | B |\n|:--- |---: |\n| a | b |\n";
    assert_eq!(
        run(one_sided, 2, 1, InsertColumnRight).as_deref(),
        Some("| A | B |  |\n|:--- |---: |--- |\n| a | b | ‸ |\n")
    );
    let crlf = "| A |\r\n|---|\r\n| a |";
    assert_eq!(
        run(crlf, 2, 0, InsertColumnRight).as_deref(),
        Some("| A |  |\r\n|---|---|\r\n| a | ‸ |")
    );
}

#[test]
fn commands_count_chars_past_escaped_pipes_and_non_ascii_text() {
    let _metrics = metrics_guard();
    let text = "| Name | Nöte |\n|---|---|\n| a\\|b | 東京 |\n";
    for (row, column, command, expected) in [
        (2, 0, DeleteColumn, "| Nöte |\n|---|\n| 東京‸ |\n"),
        (
            2,
            0,
            InsertColumnRight,
            "| Name |  | Nöte |\n|---|---|---|\n| a\\|b | ‸ | 東京 |\n",
        ),
        (
            2,
            1,
            InsertRowAbove,
            "| Name | Nöte |\n|---|---|\n|  | ‸ |\n| a\\|b | 東京 |\n",
        ),
        (2, 1, DeleteRow, "| Name | Nöte‸ |\n|---|---|\n"),
        (2, 1, DeleteColumn, "| Name |\n|---|\n| a\\|b‸ |\n"),
    ] {
        assert_eq!(
            run(text, row, column, command).as_deref(),
            Some(expected),
            "{command:?} at ({row}, {column})"
        );
    }
}

#[test]
fn the_header_row_and_the_only_column_are_not_deleted() {
    let _metrics = metrics_guard();
    let grid = table(TABLE);
    let header = target(&grid, TABLE, 0, 0);
    let set = TableCommand::available(&header);
    let expected = [false, true, true, true, false, true];
    for (command, available) in TableCommand::ALL.into_iter().zip(expected) {
        assert_eq!(
            set.contains(command),
            available,
            "{command:?} on the header"
        );
    }
    assert_eq!(run(TABLE, 0, 0, InsertRowAbove), None);
    assert_eq!(run(TABLE, 0, 1, DeleteRow), None);
    let single = "| A |\n|---|\n| a |\n";
    assert_eq!(run(single, 2, 0, DeleteColumn), None);
    // The delimiter row is never a command's cell.
    assert!(TableCommand::available(&target(&grid, TABLE, 1, 0)).is_empty());
}

/// A table of `rows` rows (header and delimiter included) of `columns`
/// one-letter cells.
fn grid_text(rows: usize, columns: usize) -> String {
    let row = |cell: &str| format!("|{}\n", format!("{cell}|").repeat(columns));
    let mut text = row(" a ");
    text.push_str(&row("---"));
    for _ in 2..rows {
        text.push_str(&row(" b "));
    }
    text
}

/// A header, a delimiter and one body row, `bytes` bytes in all.
fn table_of_bytes(bytes: usize) -> String {
    let filler = "x".repeat(bytes - 29);
    format!("| A | B |\n|---|---|\n| {filler} | y |\n")
}

fn available(text: &str, command: TableCommand) -> bool {
    let grid = table(text);
    TableCommand::available(&target(&grid, text, 2, 0)).contains(command)
}

#[test]
fn a_command_that_would_pass_a_cap_is_not_available() {
    let _metrics = metrics_guard();
    // Rows.
    assert!(available(&grid_text(MAX_TABLE_ROWS - 1, 1), InsertRowBelow));
    assert!(!available(&grid_text(MAX_TABLE_ROWS, 1), InsertRowBelow));
    assert!(!available(&grid_text(MAX_TABLE_ROWS, 1), InsertRowAbove));
    assert!(available(&grid_text(MAX_TABLE_ROWS, 1), DeleteRow));
    // Columns.
    assert!(available(&grid_text(3, 7), InsertColumnLeft));
    assert!(!available(&grid_text(3, 8), InsertColumnLeft));
    assert!(!available(&grid_text(3, 8), InsertColumnRight));
    assert!(available(&grid_text(3, 8), DeleteColumn));
    // Cells: 40 × 8 and 64 × 5 are at 320.
    assert!(!available(&grid_text(40, 8), InsertRowBelow));
    assert!(available(&grid_text(39, 8), InsertRowBelow));
    assert!(!available(&grid_text(64, 5), InsertColumnRight));
    assert!(!available(&grid_text(64, 5), InsertRowAbove));
    assert!(available(&grid_text(52, 6), InsertRowAbove));
    // Bytes: a row adds 8 bytes here, a column 10.
    assert_eq!(table(&table_of_bytes(8184)).bytes(), 8184);
    assert!(available(
        &table_of_bytes(MAX_TABLE_BYTES - 8),
        InsertRowBelow
    ));
    assert!(!available(
        &table_of_bytes(MAX_TABLE_BYTES - 7),
        InsertRowBelow
    ));
    assert!(available(
        &table_of_bytes(MAX_TABLE_BYTES - 10),
        InsertColumnRight
    ));
    assert!(!available(
        &table_of_bytes(MAX_TABLE_BYTES - 9),
        InsertColumnLeft
    ));
    assert!(available(&table_of_bytes(MAX_TABLE_BYTES), DeleteColumn));
}

/// An unterminated last row has no line break to count: a table of exactly
/// the cap is a grid, and a row or column that brings it to the cap fits.
#[test]
fn the_byte_cap_of_an_unterminated_table_counts_no_last_line_break() {
    let _metrics = metrics_guard();
    let unterminated = |bytes: usize| table_of_bytes(bytes + 1).trim_end().to_owned();
    assert_eq!(
        table(&unterminated(MAX_TABLE_BYTES)).bytes(),
        MAX_TABLE_BYTES
    );
    let lines: Vec<&str> = vec!["| A | B |", "|---|---|", "| x | y |"];
    assert!(GridTable::from_lines(0, &lines, false).is_some());
    // Inserted after the last row: a line break and the row, 8 bytes.
    assert!(available(
        &unterminated(MAX_TABLE_BYTES - 8),
        InsertRowBelow
    ));
    assert!(!available(
        &unterminated(MAX_TABLE_BYTES - 7),
        InsertRowBelow
    ));
    assert!(available(
        &unterminated(MAX_TABLE_BYTES - 10),
        InsertColumnRight
    ));
    assert!(!available(
        &unterminated(MAX_TABLE_BYTES - 9),
        InsertColumnLeft
    ));
}
