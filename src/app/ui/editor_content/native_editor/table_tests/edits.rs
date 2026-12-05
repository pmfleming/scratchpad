//! Editing inside grid cells: typing, IME commit, paste, Backspace, Delete,
//! word deletion and Cut, and the cell invariant (plan check 5): an edit
//! that would change a row's cells is refused, with no undo entry.
use super::support::{Ed, cells, char_index, key_event, metrics_guard};
use crate::app::domain::markdown::GridRow;
use eframe::egui::{self, Key, Modifiers};

const TEXT: &str = "Intro\n\n| Name | Note |\n|---|---|\n| a\\|b | x |\n|c|d|\n\nAfter";

fn grid(text: &str) -> Ed {
    let mut ed = Ed::new(text, true);
    ed.settle();
    assert!(ed.parts().is_some(), "a grid");
    ed
}

/// `text` with chars `range` replaced by `with`.
fn replaced(text: &str, range: std::ops::Range<usize>, with: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out: String = chars[..range.start].iter().collect();
    out.push_str(with);
    out.extend(&chars[range.end..]);
    out
}

/// Every row of the table at line `first` still has `columns` cells.
fn assert_rows_keep_cells(text: &str, first: usize, rows: usize, columns: usize) {
    for line in text.split('\n').skip(first).take(rows) {
        let row = GridRow::parse(line).unwrap_or_else(|| panic!("a strict row: {line:?}"));
        assert_eq!(row.cells().len(), columns, "{line:?}");
    }
}

/// Asserts the editor changed nothing: same text, undo depth and revision.
struct Unchanged {
    text: String,
    depth: usize,
    revision: u64,
}

impl Unchanged {
    fn of(ed: &Ed) -> Self {
        Self {
            text: ed.text(),
            depth: ed.undo_depth(),
            revision: ed.buffer.document_revision(),
        }
    }

    fn check(&self, ed: &Ed, what: &str) {
        assert_eq!(ed.text(), self.text, "{what}");
        assert_eq!(ed.undo_depth(), self.depth, "{what}: no undo entry");
        assert_eq!(ed.buffer.document_revision(), self.revision, "{what}");
    }
}

#[test]
fn typing_edits_the_cell_and_writes_a_pipe_escaped() {
    let _metrics = metrics_guard();
    let mut ed = grid(TEXT);
    let x = char_index(TEXT, "x |") + 1;
    ed.caret_at(x);
    ed.type_text("y");
    ed.type_text("|");
    assert_eq!(ed.text(), replaced(TEXT, x..x, "y\\|"));
    assert_eq!(ed.cursor(), x + 3);
    assert_rows_keep_cells(&ed.text(), 2, 4, 2);
}

#[test]
fn backspace_and_delete_stop_at_the_cell_edges() {
    let _metrics = metrics_guard();
    let mut ed = grid(TEXT);
    let unpadded = cells(TEXT, 5);
    let unchanged = Unchanged::of(&ed);
    for (at, key, modifiers) in [
        (unpadded[0].start, Key::Backspace, Modifiers::NONE),
        (unpadded[0].end, Key::Delete, Modifiers::NONE),
        (unpadded[1].start, Key::Backspace, Modifiers::CTRL),
        (unpadded[1].end, Key::Delete, Modifiers::CTRL),
    ] {
        ed.caret_at(at);
        ed.press_with(key, modifiers);
        unchanged.check(&ed, &format!("{key:?} at {at}"));
        assert_eq!(ed.cursor(), at);
    }
    // Word deletion stops at the edge too.
    let note = cells(TEXT, 4)[1].clone();
    ed.caret_at(note.end);
    ed.press_with(Key::Backspace, Modifiers::CTRL);
    ed.press_with(Key::Backspace, Modifiers::CTRL);
    ed.press_with(Key::Backspace, Modifiers::CTRL);
    assert_eq!(ed.text(), replaced(TEXT, note.clone(), ""));
    assert_eq!(ed.cursor(), note.start);
}

#[test]
fn key_repeat_in_one_frame_stops_at_the_cell_edge() {
    let _metrics = metrics_guard();
    let mut ed = grid(TEXT);
    let note = cells(TEXT, 4)[1].clone();
    ed.caret_at(note.end - 1);
    let mut events = vec![egui::Event::Text("|".to_owned())];
    events.extend((0..8).map(|_| key_event(Key::Backspace, Modifiers::NONE)));
    events.push(egui::Event::Text("z".to_owned()));
    let _ = ed.send(events);
    // `\|` went as a pair, then "x" and the leading space; the trailing
    // padding space stays.
    assert_eq!(ed.text(), replaced(TEXT, note.start..note.end - 1, "z"));
    assert_rows_keep_cells(&ed.text(), 2, 4, 2);
}

#[test]
fn a_backslash_before_a_pipe_is_refused() {
    let _metrics = metrics_guard();
    let mut ed = grid(TEXT);
    let unpadded = cells(TEXT, 5);
    let unchanged = Unchanged::of(&ed);
    ed.caret_at(unpadded[0].end);
    ed.type_text("\\");
    unchanged.check(&ed, "a backslash before the closing pipe");
    // Before a padding space it is just text.
    let x = char_index(TEXT, "x |") + 1;
    ed.caret_at(x);
    ed.type_text("\\");
    assert_eq!(ed.text(), replaced(TEXT, x..x, "\\"));
}

#[test]
fn deleting_an_escape_takes_the_whole_escaped_pipe() {
    let _metrics = metrics_guard();
    let escape = char_index(TEXT, "\\|b");
    let expected = replaced(TEXT, escape..escape + 2, "");
    for (at, key) in [
        (escape + 2, Key::Backspace),
        (escape + 1, Key::Backspace),
        (escape, Key::Delete),
        (escape + 1, Key::Delete),
    ] {
        let mut ed = grid(TEXT);
        ed.caret_at(at);
        ed.press(&[key]);
        assert_eq!(ed.text(), expected, "{key:?} at {at}");
        assert_eq!(ed.cursor(), escape);
    }
    // Text between the two halves would unescape the pipe.
    let mut ed = grid(TEXT);
    let unchanged = Unchanged::of(&ed);
    ed.caret_at(escape + 1);
    ed.type_text("z");
    unchanged.check(&ed, "text inside an escaped pipe");
}

#[test]
fn word_deletion_reaching_an_escape_keeps_the_cells() {
    let _metrics = metrics_guard();
    let mut ed = grid(TEXT);
    let cell = cells(TEXT, 4)[0].clone(); // " a\|b "
    ed.caret_at(cell.end - 1);
    for _ in 0..4 {
        ed.press_with(Key::Backspace, Modifiers::CTRL);
        assert_rows_keep_cells(&ed.text(), 2, 4, 2);
    }
    assert_eq!(ed.text(), replaced(TEXT, cell.start..cell.end - 1, ""));
    let mut ed = grid(TEXT);
    ed.caret_at(cell.start);
    for _ in 0..4 {
        ed.press_with(Key::Delete, Modifiers::CTRL);
        assert_rows_keep_cells(&ed.text(), 2, 4, 2);
    }
    assert_eq!(ed.text(), replaced(TEXT, cell, ""));
}

#[test]
fn ime_commit_and_paste_become_one_line_with_pipes_escaped() {
    let _metrics = metrics_guard();
    let x = char_index(TEXT, "x |") + 1;
    for (event, written) in [
        (
            egui::Event::Ime(egui::ImeEvent::Commit("p|q\nr".to_owned())),
            "p\\|q r",
        ),
        (egui::Event::Paste("1|2\r\n3\r4\n".to_owned()), "1\\|2 3 4 "),
        (egui::Event::Paste("a\\|b".to_owned()), "a\\|b"),
    ] {
        let mut ed = grid(TEXT);
        ed.caret_at(x);
        let _ = ed.send(vec![event]);
        assert_eq!(ed.text(), replaced(TEXT, x..x, written));
        assert_rows_keep_cells(&ed.text(), 2, 4, 2);
    }
    // A paste ending in a backslash before a pipe is refused whole.
    let mut ed = grid(TEXT);
    let unchanged = Unchanged::of(&ed);
    ed.caret_at(cells(TEXT, 5)[0].end);
    let _ = ed.send(vec![egui::Event::Paste("text\\".to_owned())]);
    unchanged.check(&ed, "a paste ending in a backslash");
}

#[test]
fn a_selection_inside_a_cell_is_replaced_cut_and_deleted_in_the_cell() {
    let _metrics = metrics_guard();
    let name = char_index(TEXT, "Name");
    let mut ed = grid(TEXT);
    ed.select(name, name + 4);
    ed.type_text("Ti|tle");
    assert_eq!(ed.text(), replaced(TEXT, name..name + 4, "Ti\\|tle"));

    let mut ed = grid(TEXT);
    ed.select(name + 4, name);
    let frame = ed.send(vec![egui::Event::Cut]);
    let _ = frame;
    assert_eq!(ed.text(), replaced(TEXT, name..name + 4, ""));
    assert_eq!(ed.cursor(), name);

    // A selection holding one half of an escaped pipe takes both.
    let escape = char_index(TEXT, "\\|b");
    let mut ed = grid(TEXT);
    ed.select(escape - 1, escape + 1);
    ed.press(&[Key::Delete]);
    assert_eq!(ed.text(), replaced(TEXT, escape - 1..escape + 2, ""));
}

#[test]
fn a_cut_puts_the_cell_text_on_the_clipboard() {
    let _metrics = metrics_guard();
    let name = char_index(TEXT, "Name");
    let mut ed = grid(TEXT);
    ed.select(name, name + 4);
    let frame = ed.frame(vec![egui::Event::Cut]);
    let copied =
        frame.output.platform_output.commands.iter().any(
            |command| matches!(command, egui::OutputCommand::CopyText(text) if text == "Name"),
        );
    assert!(copied, "{:?}", frame.output.platform_output.commands);
}

/// An edit table rules did not make (here plain typing above the table)
/// makes the frame's grid stale: later table keys of the same frame wait
/// for the next frame, which lays the grid out again first.
#[test]
fn table_keys_after_another_edit_in_the_same_frame_wait_one_frame() {
    let _metrics = metrics_guard();
    let mut ed = grid(TEXT);
    ed.caret_at(0);
    let down = || key_event(Key::ArrowDown, Modifiers::NONE);
    let _ = ed.frame(vec![
        egui::Event::Text("!".to_owned()),
        down(),
        down(),
        key_event(Key::End, Modifiers::NONE),
        key_event(Key::Backspace, Modifiers::NONE),
    ]);
    let typed = replaced(TEXT, 0..0, "!");
    assert_eq!(ed.text(), typed, "the table keys waited");
    assert_eq!(ed.view.deferred_editor_events.len(), 2);
    let header = cells(&typed, 2);
    assert!(header[0].start - 1 <= ed.cursor() && ed.cursor() <= header[0].end);
    let _ = ed.frame(Vec::new());
    // End went to the end of "Name", Backspace took its last letter.
    assert_eq!(
        ed.text(),
        replaced(&typed, header[0].end - 2..header[0].end - 1, "")
    );
    assert!(ed.view.deferred_editor_events.is_empty());
}

#[test]
fn undo_and_redo_restore_exact_bytes_and_selections() {
    let _metrics = metrics_guard();
    for text in [
        "| a | b |\r\n|---|---|\r\n| c | d |",
        "| a | b |\r\n|---|---|\r\n| c | d |\r\n",
        "x\n\n| a | b |\n|---|---|\n| c | d |",
    ] {
        let mut ed = grid(text);
        let first = text.lines().position(|line| line.starts_with('|')).unwrap();
        let body = cells(text, first + 2);
        ed.caret_at(body[0].end - 1);
        let steps: [&dyn Fn(&mut Ed); 4] = [
            &|ed| ed.type_text("|z"),
            &|ed| ed.press(&[Key::Backspace]),
            &|ed| ed.press_with(Key::Delete, Modifiers::CTRL),
            &|ed| {
                let _ = ed.send(vec![egui::Event::Paste("p\r\nq".to_owned())]);
            },
        ];
        let depth = ed.undo_depth();
        let mut states = vec![(ed.text(), ed.view.cursor_range)];
        for step in steps {
            ed.buffer.document_mut().seal_history_group();
            step(&mut ed);
            states.push((ed.text(), ed.view.cursor_range));
        }
        assert_eq!(
            ed.undo_depth(),
            depth + steps.len(),
            "{text:?}: one undo step each"
        );
        for state in states.iter().rev().skip(1) {
            let _ = ed.send(vec![key_event(Key::Z, Modifiers::COMMAND)]);
            assert_eq!(&(ed.text(), ed.view.cursor_range), state, "{text:?}: undo");
        }
        assert_eq!(ed.text(), text);
        for state in states.iter().skip(1) {
            let _ = ed.send(vec![key_event(Key::Y, Modifiers::COMMAND)]);
            assert_eq!(&(ed.text(), ed.view.cursor_range), state, "{text:?}: redo");
        }
        assert_rows_keep_cells(&ed.text(), first, 3, 2);
    }
}
