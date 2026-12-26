//! Where table rules do not apply, input is byte-for-byte what it is with
//! Markdown off: ragged tables, tables over a cap, tables inside a fence,
//! selections across cells; and Markdown off does no Markdown work.
use super::support::{Ed, char_index, key_event, metrics_guard};
use crate::app::capacity_metrics::capacity_metrics_snapshot;
use crate::app::domain::CursorRange;
use crate::app::domain::markdown::MAX_TABLE_COLUMNS;
use eframe::egui::{self, Key, Modifiers};
use std::fmt::Write as _;

/// The editing script: a key or text per frame.
fn script() -> Vec<Vec<egui::Event>> {
    let key = |key, modifiers| vec![key_event(key, modifiers)];
    vec![
        key(Key::ArrowRight, Modifiers::NONE),
        vec![egui::Event::Text("|".to_owned())],
        key(Key::Backspace, Modifiers::NONE),
        key(Key::Backspace, Modifiers::NONE),
        key(Key::Backspace, Modifiers::NONE),
        key(Key::Delete, Modifiers::NONE),
        key(Key::Tab, Modifiers::NONE),
        key(Key::Enter, Modifiers::NONE),
        key(Key::ArrowUp, Modifiers::NONE),
        key(Key::End, Modifiers::NONE),
        key(Key::Backspace, Modifiers::CTRL),
        vec![egui::Event::Paste("p|q\nr".to_owned())],
        key(Key::Tab, Modifiers::SHIFT),
        key(Key::Home, Modifiers::NONE),
        key(Key::Delete, Modifiers::CTRL),
    ]
}

/// One step's result: the text and selection after it, and whether a grid
/// was drawn before it.
type Step = (String, Option<CursorRange>, bool);

/// The text and selection after each step of the script from `cursor`.
fn run(
    text: &str,
    markdown: bool,
    cursor: CursorRange,
    script: Vec<Vec<egui::Event>>,
) -> Vec<Step> {
    let mut ed = Ed::new(text, markdown);
    ed.settle();
    ed.set_cursor(cursor);
    script
        .into_iter()
        .map(|events| {
            let grid = ed.parts().is_some();
            let _ = ed.send(events);
            (ed.text(), ed.view.cursor_range, grid)
        })
        .collect()
}

/// The script gives the same text and selections with Markdown on and off,
/// up to the step where the edits themselves made the table a grid (from
/// then on table rules rightly apply).
fn assert_plain(
    name: &str,
    text: &str,
    cursor: CursorRange,
    script: fn() -> Vec<Vec<egui::Event>>,
) {
    let on = run(text, true, cursor, script());
    let off = run(text, false, cursor, script());
    let compared = on.iter().take_while(|step| !step.2).count();
    assert!(
        compared >= on.len().min(5),
        "{name}: only {compared} steps compared"
    );
    for (step, (on, off)) in on.iter().zip(&off).take(compared).enumerate() {
        assert_eq!((&on.0, on.1), (&off.0, off.1), "{name}: step {step}");
    }
}

fn caret(index: usize) -> CursorRange {
    CursorRange::one(crate::app::domain::CharCursor::new(index))
}

#[test]
fn tables_that_are_not_grids_take_plain_input() {
    let _metrics = metrics_guard();
    let ragged = "x\n\n| a | b |\n|---|---|\n| c | d | e |\n\ny";
    let columns = MAX_TABLE_COLUMNS + 1;
    let mut over_cap = String::from("x\n\n");
    for row in [" h |", "---|", " v |", " r3 |", " v |"] {
        let _ = writeln!(over_cap, "|{}", row.repeat(columns));
    }
    over_cap.push_str("\ny");
    let fenced = "```\n| a | b |\n|---|---|\n| c | d |\n```\n";
    for (name, text, needle) in [
        ("ragged", ragged.to_owned(), "c |"),
        ("over the column cap", over_cap, "r3 |"),
        ("inside a fence", fenced.to_owned(), "c |"),
    ] {
        let mut ed = Ed::new(&text, true);
        ed.settle();
        assert!(ed.parts().is_none(), "{name}: plain source");
        let at = char_index(&text, needle) + 1;
        assert_plain(name, &text, caret(at), script);
    }
}

#[test]
fn a_selection_across_cells_is_plain_text() {
    let _metrics = metrics_guard();
    let text = "x\n\n| a | bb |\n|---|---|\n| c | dd |\n| e | ff |\n\ny";
    let a = char_index(text, "a |");
    let e = char_index(text, "e |");
    for cursor in [
        CursorRange::two(a, a + 4),
        CursorRange::two(a + 1, e),
        CursorRange::two(char_index(text, "| c"), char_index(text, "| e")),
    ] {
        for script in [
            (|| vec![vec![egui::Event::Text("x".to_owned())]]) as fn() -> Vec<Vec<egui::Event>>,
            || vec![vec![key_event(Key::Backspace, Modifiers::NONE)]],
            || vec![vec![key_event(Key::Delete, Modifiers::CTRL)]],
            || vec![vec![egui::Event::Paste("q|\n".to_owned())]],
            || vec![vec![egui::Event::Cut]],
        ] {
            let on = run(text, true, cursor, script());
            let off = run(text, false, cursor, script());
            assert!(on[0].2, "a grid");
            assert_eq!((&on[0].0, on[0].1), (&off[0].0, off[0].1), "{cursor:?}");
        }
    }
}

#[test]
fn markdown_off_does_no_markdown_work_while_editing_tables() {
    let _metrics = crate::app::capacity_metrics::metrics_test_guard();
    let text = "x\n\n| a | b |\n|---|---|\n| c | d |\n\ny";
    let before = capacity_metrics_snapshot();
    let _ = run(text, false, caret(char_index(text, "c |")), script());
    let after = capacity_metrics_snapshot();
    crate::profile::assert_no_markdown_work(&before, &after, "editing a table, Markdown off");
}
