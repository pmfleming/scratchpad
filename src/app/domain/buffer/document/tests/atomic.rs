//! A replacement is applied whole (text and undo record) or not at all, even
//! when another reader of the text records a read fault while it runs.
use super::super::fault_injection::fault_after_next_deletion;
use super::{CursorRange, PieceSource, TextDocument};
use crate::app::domain::buffer::TextReplacementError;

fn replace(
    document: &mut TextDocument,
    replacements: &[(std::ops::Range<usize>, &str)],
) -> Result<(), TextReplacementError> {
    let replacements: Vec<_> = replacements
        .iter()
        .map(|(range, text)| (range.clone(), (*text).to_owned()))
        .collect();
    document.replace_char_ranges_with_source(
        &replacements,
        CursorRange::default(),
        CursorRange::default(),
        PieceSource::Edit,
    )
}

#[test]
fn a_fault_recorded_after_the_deletion_does_not_split_a_replacement() {
    let mut document = TextDocument::new("tailabcdef".to_owned());
    let depth = document.operation_undo_depth();

    fault_after_next_deletion();
    replace(&mut document, &[(8..9, "Z"), (4..6, "XY")]).unwrap();

    assert_eq!(document.extract_text(), "tailXYcdZf");
    assert_eq!(document.operation_undo_depth(), depth + 1);
    let record = document.latest_operation_record().unwrap();
    let edits: Vec<_> = record
        .edits
        .iter()
        .map(|edit| (edit.deleted_text.as_str(), edit.inserted_text.as_str()))
        .collect();
    assert_eq!(edits, [("e", "Z"), ("ab", "XY")]);
    // The fault stops the next replacement before it changes anything.
    assert!(document.piece_tree().read_fault().is_some());
    assert_eq!(
        replace(&mut document, &[(0..1, "T")]),
        Err(TextReplacementError::StorageUnreadable)
    );
    assert_eq!(document.extract_text(), "tailXYcdZf");
    assert_eq!(document.operation_undo_depth(), depth + 1);
}
