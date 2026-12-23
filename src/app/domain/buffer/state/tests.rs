use super::BufferState;
use crate::app::domain::{CharCursor, CursorRange};
use std::assert_matches;

#[test]
fn unreadable_reload_preserves_dirty_metadata_and_history() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("source");
    std::fs::write(&path, "aλ\r\n".repeat(128)).unwrap();
    let (document, _) = super::TextDocument::import_utf8_file(
        &path,
        0,
        &crate::app::services::chunk_store::ImportContext::default(),
    )
    .unwrap();
    let mut buffer = BufferState::new("dirty".into(), String::new(), None);
    buffer.document = document;
    buffer.is_dirty = true;
    let before = buffer.document.history_token();
    let metrics = buffer.document.piece_tree().metrics();
    buffer.document.piece_tree().inject_read_failure_for_test();
    let loaded = BufferState::new("loaded".into(), "replacement".into(), Some(path));
    assert!(!buffer.replace_from_loaded_buffer(loaded));
    assert!(buffer.is_dirty);
    assert_eq!(buffer.name, "dirty");
    assert!(buffer.path.is_none());
    assert_eq!(buffer.document.history_token(), before);
    assert_eq!(buffer.document.piece_tree().metrics(), metrics);
}

#[test]
fn visible_control_availability_includes_line_breaks_tabs_and_format_controls() {
    assert!(
        BufferState::new("sample.txt".to_owned(), "a\nb".to_owned(), None)
            .has_visible_control_substitutions()
            .unwrap()
    );
    assert!(
        BufferState::new("sample.txt".to_owned(), "a\tb".to_owned(), None)
            .has_visible_control_substitutions()
            .unwrap()
    );
    assert!(
        BufferState::new("sample.txt".to_owned(), "a\u{200E}b".to_owned(), None)
            .has_visible_control_substitutions()
            .unwrap()
    );
    assert!(
        BufferState::new(
            "sample.txt".to_owned(),
            "a\u{200B}\u{2060}\u{FEFF}b".to_owned(),
            None
        )
        .has_visible_control_substitutions()
        .unwrap()
    );
    assert!(
        !BufferState::new("sample.txt".to_owned(), "plain".to_owned(), None)
            .has_visible_control_substitutions()
            .unwrap()
    );
}

#[test]
fn visible_control_mode_stays_on_for_a_line_that_cannot_be_read() {
    let mut buffer = BufferState::new("sample.txt".to_owned(), "a\tb".to_owned(), None);
    buffer.show_control_chars = true;
    buffer
        .document()
        .piece_tree()
        .inject_read_failure_for_test();
    assert!(buffer.has_visible_control_substitutions().is_err());
    let revision = buffer.document_revision();
    let (summary, format) = (buffer.artifact_summary.clone(), buffer.format.clone());
    buffer.apply_text_metadata_refresh(revision, summary, format);
    assert!(buffer.show_control_chars);
}

#[test]
fn visible_control_mode_auto_clears_when_last_substitution_disappears() {
    let mut buffer = BufferState::new("sample.txt".to_owned(), "a\u{200E}b".to_owned(), None);
    buffer.show_control_chars = true;

    buffer.replace_text("plain".to_owned());

    assert!(!buffer.show_control_chars);
}

#[test]
fn reliable_artifact_evidence_decrements_without_full_refresh() {
    let mut buffer = BufferState::new("sample.txt".to_owned(), "\u{1B}plain".to_owned(), None);

    buffer
        .replace_char_ranges_with_undo(&[(0..1, String::new())], cursor(0), cursor(0))
        .unwrap();

    assert_eq!(buffer.text(), "plain");
    assert!(!buffer.artifact_summary.has_ansi_sequences);
    assert!(!buffer.text_metadata_refresh_needed());
}

#[test]
fn unreliable_artifact_evidence_keeps_line_endings_and_defers_rescan() {
    let mut buffer = BufferState::new("sample.txt".to_owned(), "\u{1B}one\ntwo".to_owned(), None);
    buffer.artifact_summary.ansi_sequence_count = Some(0);

    buffer
        .replace_char_ranges_with_undo(&[(0..1, String::new())], cursor(0), cursor(0))
        .unwrap();

    assert_eq!(buffer.text(), "one\ntwo");
    assert_eq!(buffer.line_count(), 2);
    assert_eq!(buffer.format.line_ending_counts.lf, 1);
    assert!(buffer.text_metadata_refresh_needed());
}

fn cursor(index: usize) -> CursorRange {
    CursorRange::one(CharCursor::new(index))
}

#[test]
fn failed_store_refuses_large_preparation_atomically_and_old_ack_cannot_clear_new_edit() {
    let store = crate::app::services::chunk_store::ChunkStoreHandle::unavailable(
        "injected full disk".into(),
    );
    store.set_failure_limit(1024);
    let mut buffer = super::BufferState::new("note".into(), "original".into(), None);
    buffer.document_mut().bind_store(store).unwrap();
    let previous = buffer.storage_revision();
    assert!(!buffer.queue_text_preparation(
        vec![(0..0, "λ".repeat(200_000))],
        crate::app::domain::CursorRange::default(),
        None,
        crate::app::domain::PieceSource::Paste,
        None
    ));
    assert_eq!(buffer.text(), "original");
    assert!(buffer.storage_refusal.is_some());
    buffer.document_mut().insert_direct(0, "typing");
    buffer.acknowledge_storage(&previous);
    buffer.update_storage_attention(true);
    assert_matches!(
        buffer.storage_attention,
        Some(super::StorageAttention::Unsaved)
    );
    let current = buffer.storage_revision();
    buffer.acknowledge_storage(&current);
    assert!(buffer.storage_attention.is_none());
    buffer
        .document()
        .piece_tree()
        .inject_read_failure_for_test();
    buffer.update_storage_attention(false);
    assert_matches!(
        buffer.storage_attention,
        Some(super::StorageAttention::Unreadable(_))
    );
}

#[test]
fn storage_acknowledgement_survives_anchor_cow_but_rejects_a_divergent_edit() {
    let mut buffer = super::BufferState::new("revision".into(), "accepted".into(), None);
    let capture = buffer.document_snapshot();
    let committed = buffer.storage_revision();
    buffer
        .document_mut()
        .piece_tree_mut()
        .create_anchor(2, super::super::AnchorBias::Right);
    assert_eq!(buffer.storage_revision(), committed);
    buffer.acknowledge_storage(&committed);
    buffer.update_storage_attention(true);
    assert!(buffer.storage_attention.is_none());
    let mut divergent = buffer.clone();
    divergent
        .document_mut()
        .replace_text("other accepted text".into());
    divergent.acknowledge_storage(&committed);
    divergent.update_storage_attention(true);
    assert_ne!(divergent.storage_revision(), committed);
    assert!(divergent.storage_attention.is_some());
    assert_eq!(capture.extract_text(), "accepted");
}

#[test]
fn the_revision_read_without_a_snapshot_is_the_one_a_snapshot_has() {
    let mut buffer = super::BufferState::new("revision".into(), "first text".into(), None);
    let check = |buffer: &super::BufferState, step: &str| {
        let revision = buffer.document().snapshot_revision();
        assert_eq!(
            revision,
            buffer.document_snapshot().revision_key(),
            "{step}"
        );
        assert_eq!(revision, buffer.storage_revision(), "{step}");
        revision
    };
    let new = check(&buffer, "a new document");

    let document = buffer.document_mut();
    document
        .piece_tree_mut()
        .create_anchor(2, super::super::AnchorBias::Right);
    assert_eq!(check(&buffer, "an anchor"), new, "the text is the same");

    // Held as a search or a save holds it, so the next edit copies the tree.
    let held = buffer.document_snapshot();
    buffer.document_mut().insert_direct(0, "x");
    let edited = check(&buffer, "an edit");
    assert_ne!(edited, new);
    assert_eq!(held.revision_key(), new, "the snapshot keeps its own");

    let mut clone = buffer.clone();
    assert_eq!(check(&clone, "a clone"), edited);
    clone.document_mut().insert_direct(0, "y");
    buffer.document_mut().insert_direct(0, "z");
    assert_ne!(
        check(&clone, "an edited clone"),
        check(&buffer, "its edited original"),
        "same generation, different text"
    );

    let before = check(&buffer, "before a reload");
    let loaded = super::BufferState::new("revision".into(), "from disk".into(), None);
    buffer.replace_from_loaded_buffer_source(loaded, super::super::PieceSource::Load);
    assert_ne!(check(&buffer, "a reload"), before);
}

#[test]
fn history_with_many_tiny_replacements_uses_preparation_even_with_a_small_payload() {
    let mut buffer = super::BufferState::new("history".into(), "x".repeat(300_000), None);
    let replacements = (0..300)
        .rev()
        .map(|index| (index * 1000..index * 1000 + 1, "y".into()))
        .collect::<Vec<_>>();
    buffer
        .document_mut()
        .replace_char_ranges_with_source(
            &replacements,
            CursorRange::default(),
            CursorRange::default(),
            super::super::PieceSource::Edit,
        )
        .unwrap();
    let target = buffer.document().history_step_target(true).unwrap();
    assert!(buffer.document().history_needs_preparation(target));
}

/// The line count of a text as the editor has always counted it (the text
/// inspection's: line feeds, CRLFs and lone CRs, plus one).
fn inspected_line_count(text: &str) -> usize {
    super::super::detected_text_format_and_metadata(
        text,
        "UTF-8".to_owned(),
        false,
        crate::app::domain::buffer::EncodingSource::DefaultForNewFile,
        false,
    )
    .1
    .line_count
}

#[test]
fn the_line_count_counts_lf_crlf_and_lone_cr_breaks_plus_one() {
    for (text, lines) in [
        ("", 1),
        ("a", 1),
        ("a\n", 2),
        ("a\r", 2),
        ("\r\n", 2),
        ("a\rb\rc", 3),
        ("a\r\nb\nc\rd", 4),
        ("a\r\r\nb", 3),
    ] {
        assert_eq!(inspected_line_count(text), lines, "{text:?}");
        let buffer = BufferState::new("t".into(), text.to_owned(), None);
        assert_eq!(buffer.line_count(), lines, "{text:?}");
    }
}

/// Edits, undo and redo of line breaks of every kind keep the line count
/// equal to the text's: it cannot drift.
#[test]
fn edits_undo_and_redo_never_make_the_line_count_drift() {
    let mut buffer = BufferState::new("t".into(), "a\r\nb\nc\rd".to_owned(), None);
    let pieces = ["\n", "\r", "\r\n", "x\ny", "z"];
    let mut seed = 7_u64;
    let mut next = |bound: usize| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(seed >> 33).unwrap() % bound
    };
    for step in 0..300 {
        let len = buffer.current_file_length().chars;
        match next(4) {
            0 if buffer.undo_last_text_operation().is_some() => {}
            1 if buffer.redo_last_text_operation().is_some() => {}
            _ => {
                let start = next(len + 1);
                let end = (start + next(3)).min(len);
                let text = pieces[next(pieces.len())].to_owned();
                buffer
                    .replace_char_ranges_with_undo(
                        &[(start..end, text)],
                        cursor(start),
                        cursor(start),
                    )
                    .unwrap();
            }
        }
        if !buffer.text_metadata_refresh_needed() {
            let text = buffer.text();
            assert_eq!(
                buffer.line_count(),
                inspected_line_count(&text),
                "step {step}: {text:?}"
            );
        }
    }
}
