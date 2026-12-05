//! Classifying an edit for the fence index is optional work: it reads only
//! text that is already in memory and never faults the document. Text it
//! cannot see resident is left to a background rescan.
use super::support::{metrics_guard, scan, store_document};
use crate::app::domain::markdown::{DocumentFences, FenceIndexStatus};
use crate::app::domain::{CursorRange, TextDocument};

/// The document's text from `start` to its end, read fallibly.
fn tail(document: &TextDocument, start: usize) -> String {
    let tree = document.piece_tree();
    tree.try_spans_for_range(start..tree.len_chars())
        .map(|span| span.unwrap().text.to_string())
        .collect()
}

/// A replacement in resident text, right after store-backed text that can no
/// longer be read, with Markdown on: the probe around the edit must not read
/// the unreadable text, so the replacement is applied whole (deletion and
/// insertion, and its undo record) and the document is not faulted.
#[test]
fn an_edit_next_to_unreadable_text_applies_whole_and_faults_nothing() {
    let _metrics = metrics_guard();
    let prefix = "# Title\n\nprose line of some length\n".repeat(400);
    let mut stored = store_document(&prefix);
    let document = &mut stored.document;
    let at = document.piece_tree().len_chars();
    document.insert_direct(at, "tailabcdef");
    let mut fences = DocumentFences::start(document);
    scan(fences.index_mut(), document, 4096);
    assert_eq!(fences.index().status(), FenceIndexStatus::Complete);
    let depth = document.operation_undo_depth();
    document.piece_tree().store().unwrap().close_readers();

    let ab = at + 4..at + 6;
    document
        .replace_char_ranges_with_undo(
            &[(ab, "XY".to_owned())],
            CursorRange::default(),
            CursorRange::default(),
        )
        .unwrap();

    assert_eq!(document.piece_tree().read_fault(), None);
    assert_eq!(tail(document, at), "tailXYcdef");
    assert_eq!(document.operation_undo_depth(), depth + 1);
    let record = document.latest_operation_record().unwrap();
    assert_eq!(record.edits[0].deleted_text, "ab");
    assert_eq!(record.edits[0].inserted_text, "XY");
    // The edited line could not be classified from resident text: the index
    // is sent back to rescan it in the background.
    fences.catch_up(document);
    assert!(fences.index().needs_scan());
}
