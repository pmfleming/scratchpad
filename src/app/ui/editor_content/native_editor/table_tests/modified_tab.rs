//! Tab with Alt, Ctrl or Command has no table rule. Inside a drawn grid
//! cell it must not reach plain indentation, which would insert a tab
//! between the `\` and `|` of an escaped pipe (splitting the cell) or
//! before a row's opening pipe; outside a grid it indents as before.
use super::support::{Ed, cells, char_index, key_event, line_start, metrics_guard};
use eframe::egui::{Key, Modifiers};

const TEXT: &str = "Intro\n\n| a\\|b | c |\n|---|---|\n| d | e |\n\nAfter";

const MODIFIED: [Modifiers; 5] = [
    Modifiers::ALT,
    Modifiers::CTRL,
    Modifiers::COMMAND,
    Modifiers::ALT.plus(Modifiers::SHIFT),
    Modifiers::CTRL.plus(Modifiers::SHIFT),
];

/// The caret and text after Tab with `modifiers` at `from`.
fn tab(markdown: bool, from: usize, modifiers: Modifiers) -> (usize, String) {
    let mut ed = Ed::new(TEXT, markdown);
    ed.settle();
    ed.caret_at(from);
    let _ = ed.send(vec![key_event(Key::Tab, modifiers)]);
    (ed.cursor(), ed.text())
}

#[test]
fn modified_tab_inside_a_cell_changes_nothing() {
    let _metrics = metrics_guard();
    let escape = char_index(TEXT, "\\|") + 1;
    let body = cells(TEXT, 4);
    // Between `\` and `|`, inside a cell, and before the opening pipe (as
    // find or go-to leave it).
    for from in [escape, body[1].start + 1, line_start(TEXT, 4)] {
        for modifiers in MODIFIED {
            let mut ed = Ed::new(TEXT, true);
            ed.settle();
            assert!(ed.parts().is_some(), "a grid");
            let depth = ed.undo_depth();
            ed.caret_at(from);
            let _ = ed.send(vec![key_event(Key::Tab, modifiers)]);
            assert_eq!(ed.text(), TEXT, "{from} {modifiers:?}");
            assert_eq!(ed.undo_depth(), depth, "{from} {modifiers:?}");
            assert!(ed.parts().is_some(), "still a grid: {from} {modifiers:?}");
        }
    }
}

/// Outside a grid modified Tab is plain indentation, the same with
/// Markdown on as off; with Markdown off it indents inside table text too.
#[test]
fn modified_tab_outside_a_grid_stays_plain() {
    let _metrics = metrics_guard();
    let after = char_index(TEXT, "After") + 2;
    let escape = char_index(TEXT, "\\|") + 1;
    for modifiers in MODIFIED {
        assert_eq!(
            tab(true, after, modifiers),
            tab(false, after, modifiers),
            "{modifiers:?}"
        );
        if !modifiers.shift {
            assert_ne!(tab(false, after, modifiers).1, TEXT, "{modifiers:?}");
            assert_ne!(tab(false, escape, modifiers).1, TEXT, "{modifiers:?}");
        }
    }
}
