//! Adding or deleting a row moves every later table down or up a line, and
//! drawn grids are identified by their header line: after such an edit, a
//! second table of the same slice must still be governed by table rules
//! (never edited as plain text with its separators hidden), both for later
//! keys of the same frame and for menu edits and commands before the next
//! frame.
use super::super::{MenuTableEdit, MenuTableOutcome, table_edit_from_menu};
use super::commands::command;
use super::support::{Ed, cells, key_event, metrics_guard};
use crate::app::domain::markdown::{GridRow, TableCommand};
use eframe::egui::{Key, Modifiers};

const TWO_TABLES: &str = "| a | b |\n|---|---|\n| c | d |\n\n| e | f |\n|---|---|\n| g | h |\n";

/// Lines `first..first + 3` of `text`.
fn table_at(text: &str, first: usize) -> Vec<&str> {
    text.split('\n').skip(first).take(3).collect()
}

/// Tab in the first table's last cell adds a row (the second table moves
/// down a line); Down, Down, Right and Backspace arrive in the same frame.
/// The grid they would act on is stale, so they wait for the next frame,
/// which lays it out again; the second table keeps its cells and its
/// delimiter row.
#[test]
fn keys_after_a_row_is_added_wait_for_the_moved_tables_to_be_drawn() {
    let _metrics = metrics_guard();
    let mut ed = Ed::new(TWO_TABLES, true);
    ed.settle();
    assert_eq!(ed.parts().map(|parts| parts.tables.len()), Some(2));
    ed.caret_at(cells(TWO_TABLES, 2)[1].end);
    let key = |key| key_event(key, Modifiers::NONE);
    let _ = ed.frame(vec![
        key(Key::Tab),
        key(Key::ArrowDown),
        key(Key::ArrowDown),
        key(Key::ArrowRight),
        key(Key::Backspace),
    ]);
    let added = "| a | b |\n|---|---|\n| c | d |\n|  |  |\n\n| e | f |\n|---|---|\n| g | h |\n";
    assert_eq!(ed.text(), added, "the row is added, nothing else yet");
    assert_eq!(ed.view.deferred_editor_events.len(), 4, "the rest waits");

    ed.settle();
    assert!(ed.view.deferred_editor_events.is_empty());
    let text = ed.text();
    let second = table_at(&text, 5);
    assert_eq!(second[1], "|---|---|", "delimiter row untouched: {text:?}");
    for line in second {
        let cells = GridRow::parse(line).map(|row| row.cells().len());
        assert_eq!(cells, Some(2), "{line:?} keeps its cells: {text:?}");
    }
}

/// A row command on the first table, then, before any frame, a menu edit in
/// the second table: it is applied there under table rules.
#[test]
fn a_menu_edit_after_a_row_command_finds_the_moved_table() {
    let _metrics = metrics_guard();
    for (row_command, moved) in [
        (TableCommand::InsertRowBelow, 5),
        (TableCommand::DeleteRow, 3),
    ] {
        let mut ed = Ed::new(TWO_TABLES, true);
        ed.settle();
        ed.caret_at(cells(TWO_TABLES, 2)[0].start + 1);
        assert!(command(&mut ed, row_command), "{row_command:?}");
        let text = ed.text();
        let g = cells(&text, moved + 2)[0].clone();
        ed.select(g.start + 1, g.start + 2);
        let fences = ed.fences.as_ref().unwrap();
        let outcome = table_edit_from_menu(
            &mut ed.buffer,
            &mut ed.view,
            &mut fences.borrow_mut(),
            MenuTableEdit::Delete,
        );
        assert_eq!(
            outcome,
            MenuTableOutcome::Applied { cut: None },
            "{row_command:?}"
        );
        let text = ed.text();
        assert_eq!(table_at(&text, moved)[2], "|  | h |", "{row_command:?}");
    }
}

/// A row command on the first table, then, before any frame, a command in
/// the second table: it applies there.
#[test]
fn a_command_after_a_row_command_finds_the_moved_table() {
    let _metrics = metrics_guard();
    for (row_command, moved) in [
        (TableCommand::InsertRowBelow, 5),
        (TableCommand::DeleteRow, 3),
    ] {
        let mut ed = Ed::new(TWO_TABLES, true);
        ed.settle();
        ed.caret_at(cells(TWO_TABLES, 2)[0].start + 1);
        assert!(command(&mut ed, row_command), "{row_command:?}");
        let text = ed.text();
        ed.caret_at(cells(&text, moved + 2)[0].start + 1);
        assert!(
            command(&mut ed, TableCommand::InsertColumnRight),
            "{row_command:?}"
        );
        let text = ed.text();
        assert_eq!(
            table_at(&text, moved)[1],
            "|---|---|---|",
            "{row_command:?}"
        );
    }
}
