//! Row and column commands through the editor (plan check 5): every command
//! at the table's edges on owned and store-bound buffers, with LF, CRLF and
//! an unterminated last row, escaped pipes and non-ASCII cells; one undo
//! step each, undo and redo restoring exact bytes and selections; the
//! table still a grid; availability; two commands before a frame; a stale
//! drawing, a failed read and two views.
use super::super::{apply_table_command, table_commands_at_caret};
use super::support::{Ed, cells, line_of, line_start, metrics_guard};
use crate::app::domain::markdown::{GridRow, TableCommand, TableCommandSet, table_delimiter};
use crate::app::domain::{CursorRange, EditorViewState};
use TableCommand::{
    DeleteColumn, DeleteRow, InsertColumnLeft, InsertColumnRight, InsertRowAbove, InsertRowBelow,
};

/// Document line of the tables' header row.
const FIRST: usize = 2;
const LF: &str = "Intro\n\n| A | Bé |\n|---|:---:|\n| a\\|1 | 東 |\n| a2 | b2 |\n\nAfter\n";
const UNTERMINATED: &str = "Intro\n\n| A | Bé |\n|---|:---:|\n| a\\|1 | 東 |\n| a2 | b2 |";
const CARET: char = '‸';

/// Applies `command` as the context menu does, including the metadata
/// refresh the app runs after every edit.
pub(super) fn command(ed: &mut Ed, command: TableCommand) -> bool {
    let fences = ed.fences.as_ref().unwrap();
    let applied = apply_table_command(
        &mut ed.buffer,
        &mut ed.view,
        &mut fences.borrow_mut(),
        command,
    );
    ed.buffer.refresh_text_metadata();
    applied
}

/// Undo, with the line count recounted. (`BufferState`'s undo and redo
/// update the line count from the forward edit record, so it drifts; the
/// harness has no app to correct it.)
pub(super) fn undo(ed: &mut Ed) -> Option<CursorRange> {
    let selection = ed.buffer.undo_last_text_operation();
    ed.buffer.refresh_text_metadata();
    selection
}

pub(super) fn redo(ed: &mut Ed) -> Option<CursorRange> {
    let selection = ed.buffer.redo_last_text_operation();
    ed.buffer.refresh_text_metadata();
    selection
}

pub(super) fn available(ed: &mut Ed) -> Option<TableCommandSet> {
    let fences = ed.fences.as_ref().unwrap();
    table_commands_at_caret(&mut ed.buffer, &ed.view, &mut fences.borrow_mut())
}

fn grid(mut ed: Ed) -> Ed {
    ed.settle();
    assert!(ed.parts().is_some(), "a grid");
    ed
}

/// The table's lines from line `FIRST` to the blank line or the end, each
/// without its line ending.
pub(super) fn table_lines(text: &str) -> Vec<&str> {
    text.split('\n')
        .skip(FIRST)
        .take_while(|line| !line.trim().is_empty())
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect()
}

/// The rows and columns of the table, checking that it is a strict grid:
/// every row parses with the same cells and the delimiter row is valid.
pub(super) fn grid_shape(text: &str) -> (usize, usize) {
    let lines = table_lines(text);
    let columns = GridRow::parse(lines[0]).unwrap().cells().len();
    for line in &lines {
        let cells = GridRow::parse(line).map(|row| row.cells().len());
        assert_eq!(cells, Some(columns), "{line:?} in {text:?}");
    }
    assert!(table_delimiter(lines[1]).is_some(), "{text:?}");
    (lines.len(), columns)
}

/// The caret's table row and column.
fn caret_cell(ed: &Ed) -> (usize, usize) {
    let text = ed.text();
    let caret = ed.cursor();
    let line = line_of(&text, caret);
    let local = caret - line_start(&text, line);
    let row = table_lines(&text)[line - FIRST];
    let column = GridRow::parse(row).unwrap().cell_at_char(local).unwrap();
    (line - FIRST, column)
}

/// The document with [`CARET`] at the caret.
fn with_caret(ed: &Ed) -> String {
    let mut chars: Vec<char> = ed.text().chars().collect();
    chars.insert(ed.cursor(), CARET);
    chars.into_iter().collect()
}

/// The caret's cell after `command` on (`row`, `column`) of a table of
/// `rows` rows and `columns` columns, and the table's new shape.
fn expected_after(
    command: TableCommand,
    (row, column): (usize, usize),
    (rows, columns): (usize, usize),
) -> ((usize, usize), (usize, usize)) {
    match command {
        InsertRowAbove => ((row, column), (rows + 1, columns)),
        InsertRowBelow => ((row.max(1) + 1, column), (rows + 1, columns)),
        InsertColumnLeft => ((row, column), (rows, columns + 1)),
        InsertColumnRight => ((row, column + 1), (rows, columns + 1)),
        DeleteRow if row + 1 < rows => ((row, column), (rows - 1, columns)),
        DeleteRow => (
            ((row - 1) * usize::from(row > 2), column),
            (rows - 1, columns),
        ),
        DeleteColumn => ((row, column.min(columns - 2)), (rows, columns - 1)),
    }
}

/// Every command on every edge cell of `ed`'s table: exact bytes outside the
/// table, the expected shape and caret cell, one undo step, and undo and
/// redo restoring exact bytes and selections.
fn every_command_at_the_edges(mut ed: Ed, context: &str) {
    let original = ed.text();
    let shape = grid_shape(&original);
    let (prefix, suffix) = outside_table(&original);
    let crlf = original.contains("\r\n");
    for table_command in TableCommand::ALL {
        for cell in [(0, 0), (2, 0), (2, 1), (3, 1)] {
            let context = format!("{context}: {table_command:?} at {cell:?}");
            let start = cells(&original.replace('\r', ""), FIRST + cell.0)[cell.1].start;
            let start = start + if crlf { FIRST + cell.0 } else { 0 };
            ed.select(start, start + 1);
            ed.settle();
            let before = (ed.text(), ed.view.cursor_range, ed.undo_depth());
            let header_only = cell.0 == 0 && matches!(table_command, InsertRowAbove | DeleteRow);
            assert_eq!(command(&mut ed, table_command), !header_only, "{context}");
            if header_only {
                assert_eq!(
                    (ed.text(), ed.undo_depth()),
                    (before.0, before.2),
                    "{context}"
                );
                continue;
            }
            let after = (ed.text(), ed.view.cursor_range);
            let (caret, new_shape) = expected_after(table_command, cell, shape);
            assert_eq!(grid_shape(&after.0), new_shape, "{context}");
            assert_eq!(caret_cell(&ed), caret, "{context}");
            assert!(
                after.0.starts_with(&prefix) && after.0.ends_with(&suffix),
                "{context}"
            );
            if crlf {
                assert_eq!(
                    after.0.matches('\n').count(),
                    after.0.matches("\r\n").count()
                );
            }
            assert_eq!(ed.undo_depth(), before.2 + 1, "{context}: one undo step");
            ed.settle();
            let parts = ed.parts().unwrap_or_else(|| panic!("{context}: a grid"));
            assert_eq!(parts.tables[0].first_line, FIRST, "{context}");
            assert_eq!(parts.tables[0].table_rows, new_shape.0, "{context}");
            let undone = undo(&mut ed);
            assert_eq!((ed.text(), undone), (before.0, before.1), "{context}: undo");
            let redone = redo(&mut ed);
            assert_eq!((ed.text(), redone), (after.0, after.1), "{context}: redo");
            assert!(undo(&mut ed).is_some());
            assert_eq!(ed.text(), original, "{context}");
        }
    }
}

/// The text before and after the table.
fn outside_table(text: &str) -> (String, String) {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let rows = table_lines(text).len();
    (
        lines[..FIRST].concat(),
        lines[(FIRST + rows).min(lines.len())..].concat(),
    )
}

#[test]
fn every_command_at_the_table_edges_on_owned_and_store_bound_buffers() {
    let _metrics = metrics_guard();
    let crlf = LF.replace('\n', "\r\n");
    for text in [LF, UNTERMINATED, crlf.as_str()] {
        every_command_at_the_edges(grid(Ed::new(text, true)), &format!("owned {text:?}"));
        every_command_at_the_edges(grid(Ed::stored(text, true)), &format!("stored {text:?}"));
    }
}

/// `ed` with the caret at the start of the content of cell (`row`,
/// `column`) of its table, after a settled frame.
fn caret_in(ed: &mut Ed, row: usize, column: usize) {
    let text = ed.text();
    let line = FIRST + row;
    let start = line_start(&text, line);
    let row_text = text.split('\n').nth(line).unwrap();
    let parsed = GridRow::parse(row_text).unwrap();
    let content = crate::app::domain::markdown::cell_content(&parsed, column).unwrap();
    ed.caret_at(start + content.start);
    ed.settle();
}

#[test]
fn commands_write_exact_bytes_and_place_the_caret() {
    let _metrics = metrics_guard();
    let crlf = "Intro\r\n\r\n| A | B |\r\n|---|---|\r\n| a1 | b1 |\r\n";
    for (text, (row, column), table_command, expected) in [
        (
            LF,
            (3, 1),
            InsertRowBelow,
            "Intro\n\n| A | Bé |\n|---|:---:|\n| a\\|1 | 東 |\n| a2 | b2 |\n|  | ‸ |\n\nAfter\n",
        ),
        (
            LF,
            (2, 0),
            DeleteColumn,
            "Intro\n\n| Bé |\n|:---:|\n| 東‸ |\n| b2 |\n\nAfter\n",
        ),
        (
            LF,
            (0, 1),
            InsertColumnRight,
            "Intro\n\n| A | Bé | ‸ |\n|---|:---:|---|\n| a\\|1 | 東 |  |\n| a2 | b2 |  |\n\nAfter\n",
        ),
        (
            crlf,
            (2, 0),
            InsertRowAbove,
            "Intro\r\n\r\n| A | B |\r\n|---|---|\r\n| ‸ |  |\r\n| a1 | b1 |\r\n",
        ),
        (
            crlf,
            (2, 1),
            DeleteRow,
            "Intro\r\n\r\n| A | B‸ |\r\n|---|---|\r\n",
        ),
        (
            UNTERMINATED,
            (3, 0),
            InsertRowBelow,
            "Intro\n\n| A | Bé |\n|---|:---:|\n| a\\|1 | 東 |\n| a2 | b2 |\n| ‸ |  |",
        ),
        (
            UNTERMINATED,
            (3, 1),
            DeleteRow,
            "Intro\n\n| A | Bé |\n|---|:---:|\n| a\\|1 | 東‸ |",
        ),
    ] {
        for mut ed in [Ed::new(text, true), Ed::stored(text, true)] {
            ed.settle();
            caret_in(&mut ed, row, column);
            assert!(
                command(&mut ed, table_command),
                "{table_command:?} on {text:?}"
            );
            assert_eq!(with_caret(&ed), expected, "{table_command:?} on {text:?}");
        }
    }
}

/// A row keeps the line ending of the row it follows even where the file
/// prefers another (inserted text is not converted).
#[test]
fn a_new_row_keeps_the_tables_line_ending_in_a_mixed_file() {
    let _metrics = metrics_guard();
    let text = "one\ntwo\nthree\nfour\n\n| A |\r\n|---|\r\n| a |\r\n\nAfter\n";
    let mut ed = grid(Ed::new(text, true));
    assert_eq!(ed.buffer.document().preferred_line_ending_str(), "\n");
    let a = text.find("| a |").unwrap() + 2;
    ed.caret_at(a);
    ed.settle();
    assert!(command(&mut ed, InsertRowBelow));
    assert_eq!(
        ed.text(),
        text.replacen("| a |\r\n", "| a |\r\n|  |\r\n", 1)
    );
}

#[test]
fn what_is_offered_follows_the_caret() {
    let _metrics = metrics_guard();
    let mut ed = grid(Ed::new(LF, true));
    caret_in(&mut ed, 0, 1);
    let header = available(&mut ed).unwrap();
    let expected = [false, true, true, true, false, true];
    for (table_command, offered) in TableCommand::ALL.into_iter().zip(expected) {
        assert_eq!(header.contains(table_command), offered, "{table_command:?}");
    }
    caret_in(&mut ed, 3, 0);
    let body = available(&mut ed).unwrap();
    assert!(TableCommand::ALL.into_iter().all(|c| body.contains(c)));
    // The delimiter row counts as the header row; outside the table, none.
    ed.caret_at(line_start(LF, FIRST + 1) + 2);
    assert_eq!(available(&mut ed), Some(header));
    ed.caret_at(1);
    assert_eq!(available(&mut ed), None);
    // Before the next frame has drawn the edited text, none.
    caret_in(&mut ed, 2, 0);
    ed.buffer.document_mut().insert_direct(0, "x");
    ed.buffer.refresh_text_metadata();
    assert_eq!(available(&mut ed), None);
    let depth = ed.undo_depth();
    assert!(!command(&mut ed, DeleteRow), "a stale drawing does nothing");
    assert_eq!(ed.undo_depth(), depth);
    ed.settle();
    assert!(available(&mut ed).is_some());
    // A table at the row and cell caps offers no insertions.
    let rows = format!("|{}\n", " c |".repeat(8)).repeat(38);
    let full = format!(
        "Intro\n\n|{}\n|{}\n{rows}",
        " h |".repeat(8),
        "---|".repeat(8)
    );
    let mut ed = grid(Ed::new(&full, true));
    caret_in(&mut ed, 5, 3);
    let offered = available(&mut ed).unwrap();
    let expected = [false, false, false, false, true, true];
    for (table_command, offered_now) in TableCommand::ALL.into_iter().zip(expected) {
        assert_eq!(
            offered.contains(table_command),
            offered_now,
            "{table_command:?}"
        );
    }
    assert!(!command(&mut ed, InsertRowBelow));
    assert_eq!(ed.text(), full);
}

/// A second command before any frame acts on the text the first left.
#[test]
fn two_commands_back_to_back_act_on_current_text() {
    let _metrics = metrics_guard();
    for mut ed in [Ed::new(LF, true), Ed::stored(LF, true)] {
        ed.settle();
        caret_in(&mut ed, 2, 0);
        let depth = ed.undo_depth();
        assert!(command(&mut ed, InsertRowBelow));
        assert!(command(&mut ed, InsertColumnRight));
        assert_eq!(
            with_caret(&ed),
            "Intro\n\n| A |  | Bé |\n|---|---|:---:|\n| a\\|1 |  | 東 |\n|  | ‸ |  |\n| a2 |  | b2 |\n\nAfter\n"
        );
        assert!(command(&mut ed, DeleteRow));
        assert!(command(&mut ed, DeleteColumn));
        assert_eq!(ed.text(), LF);
        assert_eq!(ed.undo_depth(), depth + 4, "one undo step each");
        ed.settle();
        assert!(ed.parts().is_some());
        for _ in 0..4 {
            assert!(undo(&mut ed).is_some());
        }
        assert_eq!(ed.text(), LF);
    }
}

#[test]
fn a_failed_read_does_nothing() {
    let _metrics = metrics_guard();
    let mut ed = grid(Ed::stored(LF, true));
    caret_in(&mut ed, 2, 0);
    // The locator re-reads the table (it forgot it) and the read fails.
    ed.fences.as_ref().unwrap().borrow_mut().forget_tables();
    ed.buffer
        .document()
        .piece_tree()
        .inject_read_failure_for_test();
    let (revision, depth) = (ed.buffer.document_revision(), ed.undo_depth());
    for table_command in TableCommand::ALL {
        assert!(!command(&mut ed, table_command), "{table_command:?}");
    }
    assert_eq!(
        (ed.buffer.document_revision(), ed.undo_depth()),
        (revision, depth)
    );

    // The table is cached, but the edit's own pin fails.
    let mut ed = grid(Ed::stored(LF, true));
    caret_in(&mut ed, 2, 0);
    ed.buffer
        .document()
        .piece_tree()
        .inject_read_failure_for_test();
    let (revision, depth) = (ed.buffer.document_revision(), ed.undo_depth());
    assert!(!command(&mut ed, DeleteRow));
    assert_eq!(
        (ed.buffer.document_revision(), ed.undo_depth()),
        (revision, depth)
    );
}

/// A command in one view: the other view's caret follows the edit and its
/// next frame draws the grid it made.
#[test]
fn two_views_of_one_buffer_stay_consistent() {
    let _metrics = metrics_guard();
    let mut ed = grid(Ed::new(LF, true));
    let mut other = EditorViewState::new(ed.buffer.id);
    std::mem::swap(&mut ed.view, &mut other);
    ed.settle();
    caret_in(&mut ed, 3, 1); // "b2"
    let b2 = ed.cursor();
    std::mem::swap(&mut ed.view, &mut other);
    caret_in(&mut ed, 2, 0);
    assert!(command(&mut ed, InsertColumnLeft));
    assert!(command(&mut ed, InsertRowAbove));
    std::mem::swap(&mut ed.view, &mut other);
    assert_eq!(
        available(&mut ed),
        None,
        "its drawing is older than the text"
    );
    ed.settle();
    let text = ed.text();
    assert_eq!(grid_shape(&text), (5, 3));
    assert_eq!(ed.cursor(), char_index_of(&text, "b2"), "was {b2}");
    assert_eq!(ed.parts().unwrap().tables[0].table_rows, 5);
    assert!(command(&mut ed, DeleteColumn));
    assert_eq!(caret_cell(&ed), (4, 1));
}

fn char_index_of(text: &str, needle: &str) -> usize {
    text[..text.find(needle).unwrap()].chars().count()
}

/// A column command edits every row in one operation (here 62 rows); the
/// fence index takes it edit by edit, so the very next frame draws the
/// grid (no rescan, no frame of plain source), and so does its undo.
#[test]
fn a_column_command_on_a_long_table_is_drawn_on_the_next_frame() {
    let _metrics = metrics_guard();
    let rows = "| c | d |\n".repeat(60);
    let text = format!("Intro\n\n| A | B |\n|---|---|\n{rows}\n# After\n");
    let mut ed = grid(Ed::new(&text, true));
    caret_in(&mut ed, 10, 0);
    for table_command in [DeleteColumn, InsertColumnRight] {
        assert!(command(&mut ed, table_command), "{table_command:?}");
        let _ = ed.frame(Vec::new());
        let needs_scan = ed.fences.as_ref().unwrap().borrow().index().needs_scan();
        assert!(!needs_scan, "{table_command:?}: no rescan");
        assert!(ed.parts().is_some(), "{table_command:?}: drawn at once");
        assert!(undo(&mut ed).is_some());
        let _ = ed.frame(Vec::new());
        assert!(
            ed.parts().is_some(),
            "{table_command:?} undone: drawn at once"
        );
        assert_eq!(ed.text(), text);
    }
}
