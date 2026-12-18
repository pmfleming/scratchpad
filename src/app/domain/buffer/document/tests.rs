use super::super::history::TEXT_HISTORY_SOFT_DIVIDER_PAUSE;
use super::{
    PieceHistoryEntry, PieceSource, TextDocument, TextDocumentEditOperation,
    TextDocumentOperationRecord, TextHistoryApplyError, TextHistoryBudget,
};
use crate::app::domain::buffer::{OperationRecord, TextDocumentEditOperation as EditOperation};
use crate::app::domain::{CharCursor, CursorRange};
use std::ops::Range;
use std::time::{Duration, Instant};

mod atomic;
mod generation;
mod helpers;
mod navigation_contract;
mod replay_model;
use helpers::{
    assert_history_byte_usage_consistent, cursor, delete_edit, entry_record, history_record,
    insert_edit, insert_isolated_edit,
};

macro_rules! empty_document {
    () => {
        TextDocument::new(String::new())
    };
}

macro_rules! insert_sequence {
    ($document:expr, $text:expr) => {
        for (offset, ch) in $text.chars().enumerate() {
            insert_edit($document, offset, &ch.to_string());
        }
    };
}

macro_rules! insert_isolated_sequence {
    ($document:expr, $text:expr) => {
        for (offset, ch) in $text.chars().enumerate() {
            insert_isolated_edit($document, offset, &ch.to_string());
        }
    };
}

macro_rules! assert_entry_inserted_text {
    ($document:expr, $index:expr, $text:expr) => {
        assert_eq!(
            entry_record($document, $index).edits[0].inserted_text,
            $text
        );
    };
}

#[test]
fn large_edit_preserves_undo_redo_payload_access() {
    let mut document = TextDocument::new("base".to_owned());
    let inserted = "x".repeat(super::super::history::TEXT_HISTORY_ROOT_CHECKPOINT_MIN_BYTES);
    let inserted_chars = inserted.chars().count();
    document.insert_direct_with_source(4, &inserted, PieceSource::Paste);
    document.push_edit_operation_with_source(
        OperationRecord {
            previous_cursor: CursorRange::one(CharCursor::new(4)),
            next_cursor: CursorRange::one(CharCursor::new(4 + inserted_chars)),
            edits: vec![EditOperation {
                start_char: 4,
                deleted_text: String::new(),
                inserted_text: inserted.clone(),
                deleted_spans: Vec::new(),
            }],
        },
        PieceSource::Paste,
    );

    assert_eq!(
        document.undo_last_operation(),
        Some(CursorRange::one(CharCursor::new(4)))
    );
    assert_eq!(document.extract_text(), "base");
    assert_eq!(
        document
            .operation_from_history_entry(&document.history_entries()[1])
            .edits[0]
            .inserted_text,
        inserted
    );
    assert_eq!(
        document.redo_last_operation(),
        Some(CursorRange::one(CharCursor::new(4 + inserted_chars)))
    );
    assert_eq!(document.piece_tree().len_chars(), 4 + inserted_chars);
}

/// One keystroke script per row: how typing, deleting, pauses and caret
/// jumps group into undo entries. In a script `←` is backspace, `→` forward
/// delete, `…` a pause past the soft-divider threshold, `#` a closed
/// coalescing window (as after an unrelated edit) and `@n` a caret jump to
/// `n`; anything else is typed (a mistype is dropped, a burst through a
/// soft divider stays whole, a hard divider or newline seals). Entries are
/// joined by `·`, each its inserted text or `start-deleted+inserted`; the
/// last column is the text after one undo.
#[test]
fn keystrokes_group_into_undo_entries() {
    let phrase = "highlighting should be consistent";
    for (initial, script, text, entries, undone) in [
        ("", "abc", "abc", "abc", ""),
        ("", phrase, phrase, phrase, ""),
        ("", "abc←d", "abd", "abd", ""),
        ("", "x←y", "y", "y", ""),
        ("", "a#x←y", "ay", "a·y", "a"),
        ("abcd", "@4←←←", "a", "1-bcd+", "abcd"),
        ("", "Hi.Bye", "Hi.Bye", "Hi.·Bye", "Hi."),
        ("", "a\nb", "a\nb", "a\n·b", "a\n"),
        ("", "Hi, you", "Hi, you", "Hi, you", ""),
        ("", "Hi,… ", "Hi, ", "Hi,· ", "Hi,"),
        ("", "well-known", "well-known", "well-known", ""),
        ("", "well-…k", "well-k", "well-·k", "well-"),
        ("", "a@0b", "ba", "a·b", "a"),
        ("a.b", "@3←←←", "", "2-b+·1-.+·0-a+", "a"),
        ("a.b", "→→→", "", "0-a+·0-.+·0-b+", "b"),
    ] {
        let label = format!("{initial:?} {script:?}");
        let mut document = TextDocument::new(initial.to_owned());
        let mut caret = 0;
        let mut keys = script.chars();
        while let Some(key) = keys.next() {
            match key {
                '←' => {
                    delete_edit(&mut document, caret - 1..caret, caret, caret - 1);
                    caret -= 1;
                }
                '→' => delete_edit(&mut document, caret..caret + 1, caret, caret),
                '…' => {
                    document.history.latest_update_at = Instant::now()
                        .checked_sub(TEXT_HISTORY_SOFT_DIVIDER_PAUSE + Duration::from_millis(50));
                }
                '#' => document.history.latest_update_at = None,
                '@' => caret = keys.next().unwrap().to_digit(10).unwrap() as usize,
                typed => {
                    insert_edit(&mut document, caret, &typed.to_string());
                    caret += 1;
                }
            }
        }
        assert_eq!(document.extract_text(), text, "{label}");
        let entries: Vec<_> = entries.split('·').collect();
        let first = usize::from(!initial.is_empty());
        assert_eq!(
            document.operation_undo_depth(),
            first + entries.len(),
            "{label}"
        );
        for (index, expected) in entries.into_iter().enumerate() {
            let edit = &entry_record(&document, first + index).edits[0];
            let recorded = match edit.deleted_text.as_str() {
                "" => edit.inserted_text.clone(),
                deleted => format!("{}-{deleted}+{}", edit.start_char, edit.inserted_text),
            };
            assert_eq!(recorded, expected, "{label}: entry {index}");
        }
        document.undo_last_operation();
        assert_eq!(document.extract_text(), undone, "{label}: one undo");
    }
}

#[test]
fn prefer_next_row_flip_does_not_split_a_typing_burst() {
    let mut document = TextDocument::new(String::new());

    document.insert_direct(0, "a");
    document.push_edit_operation(OperationRecord {
        previous_cursor: cursor(0),
        next_cursor: cursor(1),
        edits: vec![EditOperation {
            start_char: 0,
            deleted_text: String::new(),
            inserted_text: "a".to_owned(),
            deleted_spans: Vec::new(),
        }],
    });

    // Same caret position, but the editor reports it with prefer_next_row=true
    // (e.g., the caret sits at the end of a soft-wrapped line).
    document.insert_direct(1, "b");
    let prev_with_flip = CursorRange::one(CharCursor {
        index: 1,
        prefer_next_row: true,
    });
    document.push_edit_operation(OperationRecord {
        previous_cursor: prev_with_flip,
        next_cursor: cursor(2),
        edits: vec![EditOperation {
            start_char: 1,
            deleted_text: String::new(),
            inserted_text: "b".to_owned(),
            deleted_spans: Vec::new(),
        }],
    });

    assert_eq!(document.extract_text(), "ab");
    assert_eq!(document.operation_undo_depth(), 1);
    assert_eq!(history_record(&document).edits[0].inserted_text, "ab");
}

#[test]
fn keyboard_redo_replays_one_history_entry_at_a_time() {
    let mut document = empty_document!();
    insert_isolated_sequence!(&mut document, "abc");

    document.undo_last_operation();
    document.undo_last_operation();

    assert_eq!(document.extract_text(), "a");
    assert_eq!(document.operation_redo_depth(), 2);

    document.redo_last_operation();

    assert_eq!(document.extract_text(), "ab");
    assert_eq!(document.operation_undo_depth(), 2);
    assert_eq!(document.operation_redo_depth(), 1);

    document.redo_last_operation();

    assert_eq!(document.extract_text(), "abc");
    assert_eq!(document.operation_undo_depth(), 3);
    assert_eq!(document.operation_redo_depth(), 0);
}

#[test]
fn target_history_redo_replays_through_the_clicked_entry() {
    let mut document = empty_document!();
    insert_isolated_sequence!(&mut document, "abc");
    let clicked_entry = document.history_entries()[2].id;

    document.undo_last_operation();
    document.undo_last_operation();

    document.navigate_history(clicked_entry).unwrap();

    assert_eq!(document.extract_text(), "abc");
    assert_eq!(document.operation_undo_depth(), 3);
    assert_eq!(document.operation_redo_depth(), 0);
}

#[test]
fn target_history_undo_replays_clicked_entry_and_later_entries() {
    let mut document = empty_document!();
    insert_isolated_sequence!(&mut document, "abc");
    let clicked_entry = document.history_entries()[1].id;

    document
        .navigate_history(document.history.tree.parent(clicked_entry).unwrap())
        .unwrap();

    assert_eq!(document.extract_text(), "a");
    assert_eq!(document.operation_undo_depth(), 1);
    assert_eq!(document.operation_redo_depth(), 2);
}

#[test]
fn multi_edit_history_undo_and_redo_apply_in_safe_order() {
    let mut document = TextDocument::new("one two one".to_owned());

    document
        .replace_char_ranges_with_undo(
            &[(8..11, "1".to_owned()), (0..3, "1".to_owned())],
            cursor(0),
            cursor(9),
        )
        .unwrap();

    assert_eq!(document.extract_text(), "1 two 1");
    document.undo_last_operation();
    assert_eq!(document.extract_text(), "one two one");
    document.redo_last_operation();
    assert_eq!(document.extract_text(), "1 two 1");
}

#[test]
fn target_history_undo_rejects_when_current_text_no_longer_matches_entry() {
    let mut document = empty_document!();
    insert_isolated_sequence!(&mut document, "abc");
    let entry_id = document.history_entries()[1].id;
    document.delete_char_range_internal(1..2);
    document.insert_raw_text_with_source("x", 1, PieceSource::Edit);

    let result = document.navigate_history(document.history.tree.parent(entry_id).unwrap());

    assert_eq!(result, Err(TextHistoryApplyError::Conflict));
    assert_eq!(document.extract_text(), "axc");
    assert_eq!(document.operation_undo_depth(), 3);
}

#[test]
fn undo_then_typing_preserves_alternative_without_coalescing_into_ancestor() {
    let mut document = empty_document!();
    insert_isolated_sequence!(&mut document, "abc");

    document.undo_last_operation();
    insert_edit(&mut document, 2, "x");

    assert_eq!(document.extract_text(), "abx");
    assert_eq!(document.operation_undo_depth(), 3);
    assert_eq!(document.operation_redo_depth(), 0);
    assert_entry_inserted_text!(&document, 1, "b");
    assert_entry_inserted_text!(&document, 2, "c");
    assert_entry_inserted_text!(&document, 3, "x");
    document.navigate_history(3).unwrap();
    assert_eq!(document.extract_text(), "abc");
}

#[test]
fn redo_then_typing_starts_a_new_coalescing_boundary() {
    let mut document = empty_document!();
    insert_isolated_sequence!(&mut document, "ab");

    document.undo_last_operation();
    document.redo_last_operation();
    insert_edit(&mut document, 2, "c");

    assert_eq!(document.extract_text(), "abc");
    assert_eq!(document.operation_undo_depth(), 3);
    assert_entry_inserted_text!(&document, 1, "b");
    assert_entry_inserted_text!(&document, 2, "c");
}

#[test]
fn empty_replacement_does_not_enter_history_or_clear_redo() {
    let mut document = empty_document!();
    insert_isolated_sequence!(&mut document, "ab");
    document.undo_last_operation();
    let revision_before = document.history_revision_counter();

    document
        .replace_char_ranges_with_undo(&[(1..1, String::new())], cursor(1), cursor(1))
        .unwrap();

    assert_eq!(document.extract_text(), "a");
    assert_eq!(document.history_revision_counter(), revision_before);
    assert_eq!(document.operation_undo_depth(), 1);
    assert_eq!(document.operation_redo_depth(), 1);
    assert!(document.latest_operation_record().is_some());
}

#[test]
fn no_op_edits_are_dropped_from_multi_edit_records() {
    let mut document = TextDocument::new("ab".to_owned());
    let before = document.visible_generation();
    document.delete_char_range_direct(1..2);
    document.push_operation_record(
        TextDocumentOperationRecord {
            previous_selection: cursor(2),
            next_selection: cursor(1),
            edits: vec![
                TextDocumentEditOperation {
                    start_char: 0,
                    deleted_text: String::new(),
                    inserted_text: String::new(),
                    deleted_spans: Vec::new(),
                },
                TextDocumentEditOperation {
                    start_char: 1,
                    deleted_text: "b".to_owned(),
                    inserted_text: String::new(),
                    deleted_spans: Vec::new(),
                },
            ],
        },
        PieceSource::SearchReplace,
    );

    assert_eq!(document.extract_text(), "a");
    assert_eq!(document.operation_undo_depth(), 2);
    let record = entry_record(&document, 1);
    assert_eq!(record.edits.len(), 1);
    assert_eq!(record.edits[0].deleted_text, "b");
    assert!(document.visible_generation() > before);
}

#[test]
fn memory_and_payload_budgets_do_not_delete_durable_changes() {
    let mut document = empty_document!();
    document.set_history_budget(TextHistoryBudget {
        per_file_byte_budget: 1 << 20,
        aggregate_byte_budget: 1 << 20,
        derived_from_memory: false,
    });
    insert_isolated_sequence!(&mut document, &"x".repeat(105));
    assert_eq!(document.history_entries().len(), 105);
    assert!(
        document
            .exported_history()
            .iter()
            .all(|e| e.has_all_payloads())
    );
    document.navigate_history(0).unwrap();
    assert_eq!(document.extract_text(), "");
    document.navigate_history(105).unwrap();
    assert_eq!(document.extract_text(), "x".repeat(105));
}

#[test]
fn cached_history_byte_usage_tracks_history_mutations() {
    let mut document = empty_document!();
    assert_history_byte_usage_consistent(&document);

    insert_sequence!(&mut document, "abc");
    assert_history_byte_usage_consistent(&document);

    delete_edit(&mut document, 2..3, 3, 2);
    assert_history_byte_usage_consistent(&document);

    document.undo_last_operation();
    insert_isolated_edit(&mut document, 0, "z");
    assert_history_byte_usage_consistent(&document);

    document.set_history_budget(TextHistoryBudget {
        per_file_byte_budget: 64 * 1024 * 1024,
        aggregate_byte_budget: 64 * 1024 * 1024,
        derived_from_memory: false,
    });
    assert_history_byte_usage_consistent(&document);

    let exported = document.exported_history();
    let mut restored = TextDocument::new(document.extract_text());
    restored.restore_exported_history(exported);
    assert_history_byte_usage_consistent(&restored);

    restored.clear_operation_history();
    assert_history_byte_usage_consistent(&restored);
}

#[test]
fn adjacent_pre_burst_backspace_coalesces_as_replacement() {
    let mut document = TextDocument::new("z".to_owned());

    insert_edit(&mut document, 1, "a");
    delete_edit(&mut document, 0..1, 2, 0);

    assert_eq!(document.extract_text(), "a");
    assert_eq!(document.operation_undo_depth(), 2);
    let record = entry_record(&document, 1);
    assert_eq!(record.edits[0].start_char, 0);
    assert_eq!(record.edits[0].deleted_text, "z");
    assert_eq!(record.edits[0].inserted_text, "a");

    document.undo_last_operation();
    assert_eq!(document.extract_text(), "z");
    document.redo_last_operation();
    assert_eq!(document.extract_text(), "a");
}

#[test]
fn tree_position_is_authoritative_when_restoring_history() {
    let mut source = empty_document!();
    insert_isolated_sequence!(&mut source, "abc");
    source.history.entries[0].flags.undone = true;
    let exported = source.exported_history();
    let mut restored = TextDocument::new("abc".into());
    restored.restore_exported_history(exported);
    assert_eq!(restored.history_now(), 3);
    assert_eq!(restored.operation_redo_depth(), 0);
    assert!(
        restored
            .history_entries()
            .iter()
            .all(|e| !e.is_undone() && e.flags.replayable)
    );
}
