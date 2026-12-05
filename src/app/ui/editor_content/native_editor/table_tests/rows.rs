//! Adding a row with Tab in the last cell or Enter on the last row: the new
//! row's text and line ending, the caret, one undo step, and the fallback
//! when the table is full.
use super::support::{Ed, cells, key_event, line_start, metrics_guard};
use crate::app::domain::markdown::{GridRow, MAX_TABLE_CELLS, MAX_TABLE_COLUMNS};
use eframe::egui::{self, Key, Modifiers};
use std::fmt::Write as _;

fn grid(text: &str) -> Ed {
    let mut ed = Ed::new(text, true);
    ed.settle();
    assert!(ed.parts().is_some(), "a grid");
    ed
}

/// `text` with `inserted` added at char `at`.
fn inserted(text: &str, at: usize, inserted: &str) -> String {
    let mut chars: Vec<char> = text.chars().collect();
    let tail = chars.split_off(at);
    chars.extend(inserted.chars());
    chars.extend(tail);
    chars.into_iter().collect()
}

#[test]
fn tab_in_the_last_cell_adds_a_row_with_the_tables_line_ending() {
    let _metrics = metrics_guard();
    for (text, last_line, ending) in [
        ("x\n\n| a | b |\n|---|---|\n| c | d |\n\ny", 4, "\n"),
        ("| a | b |\r\n|---|---|\r\n| c | d |\r\n", 2, "\r\n"),
        ("| a | b |\n|---|---|\n| c | d |", 2, "\n"),
        ("| a | b |\r\n|---|---|\r\n| c | d |", 2, "\r\n"),
    ] {
        let mut ed = grid(text);
        let last = cells(text, last_line);
        let row_end = last[1].end + 1;
        ed.caret_at(last[1].start + 1);
        let before = (ed.text(), ed.view.cursor_range, ed.undo_depth());
        ed.press(&[Key::Tab]);
        let expected = inserted(text, row_end, &format!("{ending}|  |  |"));
        assert_eq!(ed.text(), expected, "{text:?}");
        let new_row = row_end + ending.chars().count();
        assert_eq!(
            ed.selection(),
            new_row + 2..new_row + 2,
            "{text:?}: first new cell"
        );
        assert_eq!(ed.undo_depth(), before.2 + 1, "{text:?}: one undo step");
        assert!(ed.parts().is_some(), "{text:?}: still a grid");
        let _ = ed.send(vec![key_event(Key::Z, Modifiers::COMMAND)]);
        assert_eq!((ed.text(), ed.view.cursor_range), (before.0, before.1));
        let _ = ed.send(vec![key_event(Key::Y, Modifiers::COMMAND)]);
        assert_eq!(ed.text(), expected);
        assert_eq!(ed.selection(), new_row + 2..new_row + 2);
    }
}

#[test]
fn enter_on_the_last_row_adds_a_row_and_keeps_the_column() {
    let _metrics = metrics_guard();
    let text = "x\n\n| a | b | c |\n|---|---|---|\n| d | e | f |\n\ny";
    let mut ed = grid(text);
    let last = cells(text, 4);
    ed.caret_at(last[1].start + 1);
    ed.press(&[Key::Enter]);
    let row_end = last[2].end + 1;
    assert_eq!(ed.text(), inserted(text, row_end, "\n|  |  |  |"));
    assert_eq!(ed.cursor(), row_end + 1 + 5, "the middle column");
    // Typing in the same frame lands in the new cell (the locator is caught
    // up with the added row between events).
    let _ = ed.send(vec![
        key_event(Key::Enter, Modifiers::NONE),
        egui::Event::Text("g".to_owned()),
    ]);
    let text = ed.text();
    let rows: Vec<&str> = text.split('\n').skip(5).take(2).collect();
    assert_eq!(rows, ["|  |  |  |", "|  | g |  |"]);
}

#[test]
fn a_full_table_does_not_grow_the_caret_leaves_it_below() {
    let _metrics = metrics_guard();
    let rows = MAX_TABLE_CELLS / MAX_TABLE_COLUMNS;
    let mut table = String::new();
    for row in 0..rows {
        let cell = if row == 1 { "-" } else { "x" };
        let _ = writeln!(table, "|{}", format!("{cell}|").repeat(MAX_TABLE_COLUMNS));
    }
    // A line follows the table: Tab and Enter go there.
    let text = format!("{table}\nafter");
    for key in [Key::Tab, Key::Enter] {
        let mut ed = grid(&text);
        let last = cells(&text, rows - 1);
        ed.caret_at(last[MAX_TABLE_COLUMNS - 1].end);
        let depth = ed.undo_depth();
        ed.press(&[key]);
        assert_eq!(ed.text(), text, "{key:?}");
        assert_eq!(ed.undo_depth(), depth);
        assert_eq!(
            ed.cursor(),
            line_start(&text, rows),
            "{key:?}: the line below"
        );
    }
    // The table ends the document: a line break is added after it.
    let text = table.trim_end().to_owned();
    let mut ed = grid(&text);
    let last = cells(&text, rows - 1);
    ed.caret_at(last[0].start);
    ed.press(&[Key::Enter]);
    assert_eq!(ed.text(), format!("{text}\n"));
    assert_eq!(ed.cursor(), text.chars().count() + 1);
    assert!(ed.parts().is_some(), "still a grid");
    assert!(
        ed.text()
            .split('\n')
            .take(rows)
            .all(|line| GridRow::parse(line).is_some())
    );
}
