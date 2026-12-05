//! Large pastes into a cell: the pasted string goes to the preparation
//! worker without a copy on the UI thread (and stays whole for plain
//! handling when no table rule takes it), and the decision to queue looks
//! at the size that will be written, which escaping pipes can double.
use super::super::table_input::{CellText, TableAction, TableInput, TableOutcome};
use super::support::{Ed, char_index, metrics_guard};
use crate::app::domain::PieceSource;
use crate::app::domain::buffer::BULK_TEXT_BYTES;
use eframe::egui;

const TEXT: &str = "Intro\n\n| Name | Note |\n|---|---|\n| a | b |\n\nAfter";

fn grid() -> Ed {
    let mut ed = Ed::new(TEXT, true);
    ed.settle();
    assert!(ed.parts().is_some(), "a grid");
    ed
}

/// A paste event's text lent to table rules, as the keyboard pass lends it.
fn paste_owned(ed: &mut Ed, text: &mut String) -> TableOutcome {
    let (revision, parts) = ed.view.drawn_grids.clone().unwrap();
    let fences = ed.fences.as_ref().unwrap();
    let mut fences = fences.borrow_mut();
    let action = TableAction::Insert {
        text: CellText::Owned(text),
        source: PieceSource::Paste,
    };
    TableInput::new(&mut fences, &parts, revision).apply(action, &mut ed.buffer, &mut ed.view)
}

/// Where the queued text's bytes are.
fn queued_text(ed: &mut Ed) -> *const u8 {
    assert!(ed.buffer.is_preparing_text(), "queued for the worker");
    let request = ed.buffer.take_text_preparation().unwrap();
    let texts: Vec<*const u8> = request
        .replacement_texts()
        .map(|text| text.as_ptr())
        .collect();
    assert_eq!(texts.len(), 1);
    ed.buffer.retry_text_preparation(request);
    texts[0]
}

#[test]
fn a_queued_cell_paste_hands_over_the_pasted_string_itself() {
    let _metrics = metrics_guard();
    let mut ed = grid();
    ed.caret_at(char_index(TEXT, "Name"));
    let mut pasted = "word ".repeat(BULK_TEXT_BYTES / 5 + 1);
    let bytes = pasted.as_ptr();
    let outcome = paste_owned(&mut ed, &mut pasted);
    assert_eq!(outcome, TableOutcome::Done { changed: false });
    assert_eq!(queued_text(&mut ed), bytes, "the paste was copied");
    assert!(pasted.is_empty(), "taken, not copied");
}

#[test]
fn a_large_paste_outside_a_cell_is_left_whole_for_plain_handling() {
    let _metrics = metrics_guard();
    let mut ed = grid();
    ed.caret_at(char_index(TEXT, "After"));
    let mut pasted = "word ".repeat(BULK_TEXT_BYTES / 5 + 1);
    let (bytes, len) = (pasted.as_ptr(), pasted.len());
    assert_eq!(paste_owned(&mut ed, &mut pasted), TableOutcome::Plain);
    assert_eq!((pasted.as_ptr(), pasted.len()), (bytes, len));
    assert!(!ed.buffer.is_preparing_text());
}

/// 200 KiB of pipes is under the queueing size as pasted, but escaped it
/// is 400 KiB: it is queued, not written on the UI thread.
#[test]
fn a_paste_that_escaping_doubles_past_the_bulk_size_is_queued() {
    let _metrics = metrics_guard();
    let mut ed = grid();
    ed.caret_at(char_index(TEXT, "Name"));
    let pipes = "|".repeat(200 * 1024);
    assert!(pipes.len() < BULK_TEXT_BYTES);
    let _ = ed.send(vec![egui::Event::Paste(pipes)]);
    assert_eq!(ed.text(), TEXT, "nothing written on the UI thread");
    let prepared = ed
        .buffer
        .take_text_preparation()
        .expect("queued for the worker")
        .prepare()
        .unwrap();
    assert!(ed.buffer.install_prepared_text(prepared).is_ok());
    let escaped = "\\|".repeat(200 * 1024);
    assert!(
        ed.text()
            .starts_with(&format!("Intro\n\n| {escaped}Name |"))
    );
    assert!(ed.buffer.undo_last_text_operation().is_some());
    assert_eq!(ed.text(), TEXT, "one undo step");
}
