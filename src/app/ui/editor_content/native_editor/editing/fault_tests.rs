//! The editor's own edits (typing over a selection, deleting, cutting,
//! indenting) are applied whole or not at all, and report which.
use super::{
    BufferState, CharCursor, CursorRange, apply_backspace, apply_cut, apply_indent, apply_outdent,
    apply_text_insert_with_source,
};
use crate::app::domain::PieceSource;
use crate::app::domain::buffer::fault_injection::fault_after_next_deletion;
use crate::app::services::settings_store::IndentationStyle;
use eframe::egui;

fn buffer(text: &str) -> BufferState {
    BufferState::new("sample.txt".to_owned(), text.to_owned(), None)
}

#[test]
fn typing_over_a_selection_is_whole_when_a_fault_arrives_after_the_deletion() {
    let mut buffer = buffer("tailabcdef");
    let depth = buffer.document().operation_undo_depth();

    fault_after_next_deletion();
    let next = apply_text_insert_with_source(
        &mut buffer,
        &CursorRange::two(4, 6),
        "XY",
        PieceSource::Edit,
    );

    assert_eq!(next, Some(CursorRange::one(CharCursor::new(6))));
    assert_eq!(buffer.text(), "tailXYcdef");
    assert_eq!(buffer.document().operation_undo_depth(), depth + 1);
    let record = buffer.document().latest_operation_record().unwrap();
    assert_eq!(record.edits[0].deleted_text, "ab");
    assert_eq!(record.edits[0].inserted_text, "XY");
}

#[test]
fn edits_on_unreadable_text_change_nothing_and_say_so() {
    let mut buffer = buffer("one\n\ttwo\nthree");
    buffer
        .document()
        .piece_tree()
        .inject_read_failure_for_test();
    let depth = buffer.document().operation_undo_depth();
    let all = CursorRange::two(0, 13);

    let typed = apply_text_insert_with_source(&mut buffer, &all, "x", PieceSource::Edit);
    let deleted = apply_backspace(
        &mut buffer,
        &CursorRange::one(CharCursor::new(2)),
        &egui::Modifiers::default(),
    );
    let cut = apply_cut(&mut buffer, &all);
    let indented = apply_indent(&mut buffer, &all, IndentationStyle::TabCharacter, 4);
    let outdented = apply_outdent(&mut buffer, &all, 4);

    assert_eq!(
        (typed, deleted, indented, outdented),
        (None, None, None, None)
    );
    assert!(cut.is_none());
    assert_eq!(buffer.document().operation_undo_depth(), depth);
    assert_eq!(buffer.text(), "one\n\ttwo\nthree");
}
