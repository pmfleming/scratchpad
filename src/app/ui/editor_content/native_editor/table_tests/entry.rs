//! Every entry point keeps the cell invariant: large queued paste,
//! middle-click paste, the context menu's Cut, Delete and Unicode insert,
//! two views of one buffer, and store-bound buffers.
use super::super::{MenuTableEdit, MenuTableOutcome, table_edit_from_menu};
use super::support::{Ed, cells, char_index, key_event, metrics_guard};
use crate::app::domain::EditorViewState;
use crate::app::domain::buffer::BULK_TEXT_BYTES;
use crate::app::domain::markdown::GridRow;
use eframe::egui::{self, Key, Modifiers};

const TEXT: &str = "Intro\n\n| Name | Note |\n|---|---|\n| a\\|b | p\\q|\n\nAfter";

fn grid(ed: Ed) -> Ed {
    let mut ed = ed;
    ed.settle();
    assert!(ed.parts().is_some(), "a grid");
    ed
}

fn row_cells(text: &str, line: usize) -> usize {
    let row = text.split('\n').nth(line).unwrap();
    GridRow::parse(row)
        .unwrap_or_else(|| panic!("{row:?}"))
        .cells()
        .len()
}

fn menu(ed: &mut Ed, edit: MenuTableEdit<'_>) -> MenuTableOutcome {
    let fences = ed.fences.as_ref().unwrap();
    table_edit_from_menu(&mut ed.buffer, &mut ed.view, &mut fences.borrow_mut(), edit)
}

#[test]
fn a_large_queued_paste_is_written_into_one_cell() {
    let _metrics = metrics_guard();
    let mut ed = grid(Ed::new(TEXT, true));
    let name = char_index(TEXT, "Name");
    ed.caret_at(name);
    let pasted = "a|b\r\nc\n".repeat(BULK_TEXT_BYTES / 6);
    let _ = ed.send(vec![egui::Event::Paste(pasted.clone())]);
    assert!(ed.buffer.is_preparing_text(), "queued for the worker");
    let prepared = ed
        .buffer
        .take_text_preparation()
        .unwrap()
        .prepare()
        .unwrap();
    assert!(ed.buffer.install_prepared_text(prepared).is_ok());
    let text = ed.text();
    assert_eq!(
        text.lines().count(),
        TEXT.lines().count(),
        "no line was added"
    );
    assert_eq!(row_cells(&text, 2), 2, "the header keeps its cells");
    let written = "a\\|b c ".repeat(BULK_TEXT_BYTES / 6);
    assert!(text.starts_with(&format!("Intro\n\n| {written}Name |")));
    assert!(ed.buffer.undo_last_text_operation().is_some());
    assert_eq!(ed.text(), TEXT, "one undo step restores the bytes");

    // A large paste that would escape the closing pipe is refused whole.
    let mut ed = grid(Ed::new(TEXT, true));
    ed.caret_at(char_index(TEXT, "q|") + 1);
    let _ = ed.send(vec![egui::Event::Paste(format!("{pasted}\\"))]);
    assert!(!ed.buffer.is_preparing_text());
    assert_eq!(ed.text(), TEXT);
}

#[test]
fn a_middle_click_paste_is_written_into_the_cell_under_the_pointer() {
    let _metrics = metrics_guard();
    let mut ed = grid(Ed::new(TEXT, true));
    let frame = ed.settle();
    let name = char_index(TEXT, "Name");
    let (_, x, y) = super::support::glyph_left(&frame.galley, name + 2);
    let pos = frame.origin + egui::vec2(x, y);
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Middle,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let _ = ed.frame(vec![
        egui::Event::PointerMoved(pos),
        button(true),
        egui::Event::Paste("x|y\nz".to_owned()),
    ]);
    let _ = ed.frame(vec![button(false)]);
    let text = ed.text();
    assert!(text.contains("| Nax\\|y zme |"), "{text}");
    assert_eq!(row_cells(&text, 2), 2);
}

#[test]
fn context_menu_edits_keep_the_cells() {
    let _metrics = metrics_guard();
    let escape = char_index(TEXT, "\\|b");
    // Delete: a selection holding half of an escaped pipe takes it whole.
    let mut ed = grid(Ed::new(TEXT, true));
    ed.select(escape - 1, escape + 1);
    assert_eq!(
        menu(&mut ed, MenuTableEdit::Delete),
        MenuTableOutcome::Applied { cut: None }
    );
    assert_eq!(ed.text(), TEXT.replacen("a\\|", "", 1));
    assert_eq!(ed.cursor(), escape - 1);
    // Cut: the cell text goes to the clipboard.
    let mut ed = grid(Ed::new(TEXT, true));
    let name = char_index(TEXT, "Name");
    ed.select(name, name + 4);
    assert_eq!(
        menu(&mut ed, MenuTableEdit::Cut),
        MenuTableOutcome::Applied {
            cut: Some("Name".to_owned())
        }
    );
    assert_eq!(ed.text(), TEXT.replacen("Name", "", 1));
    // Deleting "q" would leave "p\|": refused, nothing recorded.
    let mut ed = grid(Ed::new(TEXT, true));
    let q = char_index(TEXT, "q|");
    ed.select(q, q + 1);
    let depth = ed.undo_depth();
    assert_eq!(
        menu(&mut ed, MenuTableEdit::Delete),
        MenuTableOutcome::Refused
    );
    assert_eq!(menu(&mut ed, MenuTableEdit::Cut), MenuTableOutcome::Refused);
    assert_eq!((ed.text(), ed.undo_depth()), (TEXT.to_owned(), depth));
    // A Unicode insert is written like typed text.
    ed.caret_at(name);
    assert_eq!(
        menu(&mut ed, MenuTableEdit::Insert("|")),
        MenuTableOutcome::Applied { cut: None }
    );
    assert_eq!(ed.text(), TEXT.replacen("Name", "\\|Name", 1));
    ed.settle();
    // A selection across cells, or outside the table, is plain.
    ed.select(name, escape);
    assert_eq!(
        menu(&mut ed, MenuTableEdit::Delete),
        MenuTableOutcome::Plain
    );
    ed.select(0, 3);
    assert_eq!(menu(&mut ed, MenuTableEdit::Cut), MenuTableOutcome::Plain);
}

#[test]
fn a_context_menu_edit_on_a_stale_drawing_is_refused() {
    let _metrics = metrics_guard();
    let mut ed = grid(Ed::new(TEXT, true));
    // The text changes after the frame drew the grid, with no frame since.
    ed.buffer.document_mut().insert_direct(0, "new ");
    let name = char_index(TEXT, "Name") + 4;
    ed.select(name, name + 4);
    assert_eq!(
        menu(&mut ed, MenuTableEdit::Delete),
        MenuTableOutcome::Refused
    );
    ed.settle();
    assert_eq!(
        menu(&mut ed, MenuTableEdit::Delete),
        MenuTableOutcome::Applied { cut: None }
    );
}

/// An edit in one view: the other view's grid and caret stay consistent,
/// and table rules apply there too.
#[test]
fn two_views_of_one_buffer_stay_consistent() {
    let _metrics = metrics_guard();
    let mut ed = grid(Ed::new(TEXT, true));
    let mut other = EditorViewState::new(ed.buffer.id);
    std::mem::swap(&mut ed.view, &mut other);
    ed.settle();
    let note = cells(TEXT, 4)[1].clone();
    ed.caret_at(note.start + 2); // " p|\q"
    std::mem::swap(&mut ed.view, &mut other);
    let name = char_index(TEXT, "Name");
    ed.caret_at(name);
    ed.type_text("A|");
    std::mem::swap(&mut ed.view, &mut other);
    ed.settle();
    assert!(ed.parts().is_some(), "the other view draws the grid");
    assert_eq!(
        ed.cursor(),
        note.start + 2 + 3,
        "its caret followed the edit"
    );
    ed.press(&[Key::Backspace]);
    let expected = TEXT
        .replacen("Name", "A\\|Name", 1)
        .replacen(" p\\q|", " \\q|", 1);
    assert_eq!(ed.text(), expected);
    ed.press(&[Key::Backspace, Key::Backspace]);
    let expected = expected.replacen(" \\q|", "\\q|", 1);
    assert_eq!(ed.text(), expected, "Backspace stops at the cell edge");
    std::mem::swap(&mut ed.view, &mut other);
    ed.settle();
    ed.press(&[Key::End]);
    assert_eq!(ed.cursor(), char_index(&expected, "Name") + 4);
}

#[test]
fn store_bound_buffers_follow_the_same_rules() {
    let _metrics = metrics_guard();
    let mut ed = grid(Ed::stored(TEXT, true));
    let note = cells(TEXT, 4)[1].clone();
    ed.caret_at(note.end);
    let _ = ed.send(vec![
        egui::Event::Text("|".to_owned()),
        key_event(Key::Backspace, Modifiers::NONE),
        key_event(Key::Backspace, Modifiers::NONE),
    ]);
    // `\|` went as a pair; taking "q" would leave "p\" escaping the pipe.
    let text = ed.text();
    assert_eq!(text, TEXT);
    ed.press(&[Key::Tab]);
    assert_eq!(row_cells(&ed.text(), 5), 2, "a row was added");
    let _ = ed.send(vec![key_event(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(ed.text(), text);
}
