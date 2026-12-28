//! Table rules on a store-bound buffer whose text outside the edited row is
//! not in memory and can no longer be read (the store's readers closed after
//! the table was cached and drawn). Every rule that needs such a line does
//! nothing: no panic, no edit.
use super::super::table_input::{CellText, Motion, TableAction, TableInput, TableOutcome};
use super::super::{apply_table_command, editing};
use super::support::{Ed, line_start, metrics_guard};
use crate::app::domain::markdown::{Emphasis, MAX_TABLE_ROWS, TableCommand};
use crate::app::domain::{CursorRange, PieceSource};
use eframe::egui;

/// Lines of prose before the table: about 300 KiB, several stored chunks.
const PROSE_LINES: usize = 5_000;
/// Document line of the header row.
const FIRST: usize = PROSE_LINES + 1;
/// Rows, header and delimiter included.
const ROWS: usize = 100;
const ROW: &str = "| 1 | 2 | 3 |";

fn text(rows: usize) -> String {
    let mut text =
        "Prose before the table, long enough to fill several chunks.\n".repeat(PROSE_LINES);
    text.push_str("\n| a | b | c |\n|---|---|---|\n");
    for _ in 2..rows {
        text.push_str(ROW);
        text.push('\n');
    }
    text.push_str("\nAfter\n");
    text
}

/// The table of `rows` rows drawn as a grid with its last ones in view.
fn drawn(text: &str, rows: usize) -> Ed {
    let mut ed = Ed::stored(text, true);
    ed.top_line = FIRST + rows - 21;
    ed.settle();
    assert!(
        ed.parts().is_some_and(|parts| parts.tables.len() == 1),
        "a grid"
    );
    ed
}

fn close_readers(ed: &Ed) {
    ed.buffer
        .document()
        .piece_tree()
        .store()
        .unwrap()
        .close_readers();
}

/// The caret in "zz" typed into a body row (resident edit text); every
/// other line, the caret row's start included, is in the store.
fn caret_in_typed_text() -> Ed {
    let text = text(ROWS);
    let mut ed = drawn(&text, ROWS);
    let at = line_start(&text, FIRST + 60) + 2;
    ed.buffer.document_mut().insert_direct(at, "zz");
    ed.settle();
    ed.caret_at(at + 1);
    close_readers(&ed);
    ed
}

/// The last row rewritten with both its line breaks, so that row is
/// resident edit text; the rows above it and the line below are in the
/// store. The caret at line-local char `local` of that row of a table of
/// `rows` rows.
fn caret_in_resident_last_row(rows: usize, local: usize) -> Ed {
    let text = text(rows);
    let mut ed = drawn(&text, rows);
    let last = FIRST + rows - 1;
    let start = line_start(&text, last);
    let next = line_start(&text, last + 1);
    ed.buffer
        .document_mut()
        .replace_char_ranges_with_undo(
            &[(start - 1..next, format!("\n{ROW}\n"))],
            CursorRange::default(),
            CursorRange::default(),
        )
        .unwrap();
    ed.settle();
    ed.caret_at(start + local);
    close_readers(&ed);
    ed
}

/// Applies `action` with the view's drawn grid, as the keyboard pass does.
fn act(ed: &mut Ed, action: TableAction<'_>) -> TableOutcome {
    let (revision, parts) = ed.view.drawn_grids.clone().unwrap();
    let fences = ed.fences.as_ref().unwrap();
    let mut fences = fences.borrow_mut();
    TableInput::new(&mut fences, &parts, revision).apply(action, &mut ed.buffer, &mut ed.view)
}

fn assert_unchanged(ed: &Ed, before: (u64, usize, usize), what: &str) {
    let now = (ed.buffer.document_revision(), ed.undo_depth(), ed.cursor());
    assert_eq!(now, before, "{what}: no edit, no caret move");
}

fn state(ed: &Ed) -> (u64, usize, usize) {
    (ed.buffer.document_revision(), ed.undo_depth(), ed.cursor())
}

const KEYS: [TableAction<'static>; 9] = [
    TableAction::Move(Motion::Up),
    TableAction::Move(Motion::Down),
    TableAction::Move(Motion::Left { word: false }),
    TableAction::Move(Motion::Right { word: false }),
    TableAction::Move(Motion::Home),
    TableAction::NextCell { backward: false },
    TableAction::NextCell { backward: true },
    TableAction::CellBelow,
    TableAction::Insert {
        text: CellText::Borrowed("q"),
        source: PieceSource::Edit,
    },
];

#[test]
fn rules_do_nothing_when_the_caret_row_cannot_be_read() {
    let _metrics = metrics_guard();
    for action in KEYS {
        let mut ed = caret_in_typed_text();
        let before = state(&ed);
        let what = format!("{action:?}");
        let outcome = act(&mut ed, action);
        assert_eq!(outcome, TableOutcome::Unavailable, "{what}");
        assert_unchanged(&ed, before, &what);
    }
}

#[test]
fn commands_do_nothing_when_the_caret_row_cannot_be_read() {
    let _metrics = metrics_guard();
    for table_command in TableCommand::ALL {
        let mut ed = caret_in_typed_text();
        let before = state(&ed);
        let fences = ed.fences.as_ref().unwrap();
        let applied = apply_table_command(
            &mut ed.buffer,
            &mut ed.view,
            &mut fences.borrow_mut(),
            table_command,
        );
        assert!(!applied, "{table_command:?}");
        assert_unchanged(&ed, before, &format!("{table_command:?}"));
    }
}

/// From a readable last row, each rule that needs a line above it or the
/// line below it (Up, Left and Shift+Tab into the row above; Tab and Enter
/// at the row cap, which leave the table to the line below) does nothing,
/// and each command does nothing.
#[test]
fn rules_and_commands_that_need_an_unreadable_line_do_nothing() {
    let _metrics = metrics_guard();
    // Cells run between the pipes: the first starts after the opening pipe,
    // the last ends at the closing pipe.
    let first_cell = 1;
    let last_cell_end = ROW.len() - 1;
    let next_cell = |backward| TableAction::NextCell { backward };
    let left = TableAction::Move(Motion::Left { word: false });
    for (rows, local, action) in [
        (ROWS, first_cell, TableAction::Move(Motion::Up)),
        (ROWS, first_cell, left),
        (ROWS, first_cell, next_cell(true)),
        (MAX_TABLE_ROWS, last_cell_end, next_cell(false)),
        (MAX_TABLE_ROWS, first_cell, TableAction::CellBelow),
    ] {
        let mut ed = caret_in_resident_last_row(rows, local);
        let before = state(&ed);
        let what = format!("{action:?}");
        let outcome = act(&mut ed, action);
        assert_eq!(outcome, TableOutcome::Done { changed: false }, "{what}");
        assert_unchanged(&ed, before, &what);
    }
    for table_command in TableCommand::ALL {
        let mut ed = caret_in_resident_last_row(ROWS, first_cell);
        let before = state(&ed);
        let fences = ed.fences.as_ref().unwrap();
        let applied = apply_table_command(
            &mut ed.buffer,
            &mut ed.view,
            &mut fences.borrow_mut(),
            table_command,
        );
        assert!(!applied, "{table_command:?}");
        assert_unchanged(&ed, before, &format!("{table_command:?}"));
    }
}

/// The readable row itself stays editable: typing in it needs no other
/// line.
#[test]
fn typing_in_a_readable_row_still_works() {
    let _metrics = metrics_guard();
    let mut ed = caret_in_resident_last_row(ROWS, 3);
    let depth = ed.undo_depth();
    let outcome = act(
        &mut ed,
        TableAction::Insert {
            text: CellText::Borrowed("q"),
            source: PieceSource::Edit,
        },
    );
    assert_eq!(outcome, TableOutcome::Done { changed: true });
    assert_eq!(ed.undo_depth(), depth + 1);
}

#[test]
fn formatting_does_nothing_when_the_caret_line_cannot_be_read() {
    let _metrics = metrics_guard();
    for key in [egui::Key::B, egui::Key::I, egui::Key::K] {
        let mut ed = caret_in_typed_text();
        let before = state(&ed);
        let cursor = ed.view.cursor_range.unwrap();
        let fences = &mut ed.fences.as_ref().unwrap().borrow_mut();
        let next = match key {
            egui::Key::K => editing::apply_link(&mut ed.buffer, &cursor, fences),
            egui::Key::B => {
                editing::apply_emphasis(&mut ed.buffer, &cursor, fences, Emphasis::Strong)
            }
            _ => editing::apply_emphasis(&mut ed.buffer, &cursor, fences, Emphasis::Italic),
        };
        assert!(next.is_none(), "{key:?}");
        let _ = fences;
        assert_unchanged(&ed, before, &format!("{key:?}"));
    }
}
