//! Large dirty-buffer autosave workload shared by the performance lens resource probe.
use super::events::{StepDescriptor, StepOutcome, emit_prepared_operation};
use super::{
    BufferState, CharCursor, CursorRange, EditOperation, MB, OperationRecord, PieceSource,
    SessionStore, WorkspaceTab, unique_probe_root,
};
use std::time::Instant;

pub(super) fn insert(buffer: &mut BufferState, at: usize, text: &str) {
    let document = buffer.document_mut();
    document.insert_direct_with_source(at, text, PieceSource::Paste);
    document.push_edit_operation_with_source(
        OperationRecord {
            previous_cursor: CursorRange::one(CharCursor::new(at)),
            next_cursor: CursorRange::one(CharCursor::new(at + text.chars().count())),
            edits: vec![EditOperation {
                start_char: at,
                deleted_text: String::new(),
                inserted_text: text.into(),
                deleted_spans: Vec::new(),
            }],
        },
        PieceSource::Paste,
    );
    buffer.is_dirty = true;
}

// Stable, non-repeating ASCII: a repeated line would grossly overstate deduplication.
pub(super) fn fixture(bytes: usize) -> String {
    let mut state = 0x1234_5678_u64;
    (0..bytes)
        .map(|i| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            if i % 80 == 79 {
                '\n'
            } else {
                (b' ' + (state % 95) as u8) as char
            }
        })
        .collect()
}

pub(super) fn run() {
    let root = unique_probe_root("large-dirty-save");
    std::fs::create_dir_all(&root).expect("create isolated save fixture");
    let mut buffer = BufferState::new("50-MiB-unsaved".into(), fixture(34 * MB), None);
    // The payload stays allocated through the saves, as the heap figures expect.
    let payload = fixture(16 * MB);
    paste_history(&mut buffer, &payload);
    let mut tabs = vec![WorkspaceTab::new(buffer)];
    let store = SessionStore::new(root.clone());
    store
        .persist(&tabs, 0, 16.0, false)
        .expect("seed large session");
    // Initial persistence and fixture construction are excluded. Include capture,
    // serialization, FULL synchronous commit and any automatic checkpoint in saves.
    for step in 0..9 {
        emit_one_character_save(&store, &mut tabs, step);
    }
    drop(store); // checkpoint-on-close is outside the save samples
    verify_reopened(&root, &tabs);
    std::fs::remove_dir_all(root).expect("remove isolated save fixture");
}

/// Pastes the 16 MiB `payload` at the end of the 34 MiB buffer in 16 KiB
/// edits, so its history holds 50 MiB.
fn paste_history(buffer: &mut BufferState, payload: &str) {
    for chunk in payload.as_bytes().chunks(16 * 1024) {
        let at = buffer.document().piece_tree().len_chars();
        insert(buffer, at, std::str::from_utf8(chunk).unwrap());
    }
    // Initial contents now form a replayable Load entry. Keep the production
    // history intact and account for its payload instead of hiding that cost.
    assert_eq!(buffer.document().operation_undo_depth(), 1025);
    assert_eq!(
        buffer
            .document()
            .try_exported_history()
            .expect("readable fixture history")
            .iter()
            .map(|e| e.payload_bytes())
            .sum::<usize>(),
        50 * MB
    );
}

/// Inserts one character at the start, middle or end, by `step`, and times
/// the autosave that follows.
fn emit_one_character_save(store: &SessionStore, tabs: &mut [WorkspaceTab], step: usize) {
    let len = tabs[0].buffers.buffer.document().piece_tree().len_chars();
    let at = match step % 3 {
        0 => 1,
        1 => len / 2,
        _ => len,
    };
    insert(&mut tabs[0].buffers.buffer, at, "x");
    let history = tabs[0]
        .buffers
        .buffer
        .document()
        .try_exported_history()
        .expect("readable fixture history");
    let history_payload_bytes = history.iter().map(|e| e.payload_bytes()).sum::<usize>();
    let history_entries = history.len();
    drop(history);
    emit_prepared_operation(
        StepDescriptor {
            scenario: "large_dirty_buffer_save",
            scenario_label: "One-character autosave: 50 MiB buffer, 50 MiB history",
            workload_family: "session-persistence",
            focus: "write-amplification",
            step_index: step,
            workload_value: 50 * MB,
            workload_unit: "bytes",
            workload_label: format!("50 MiB + 50 MiB history; insertion at {at}"),
        },
        serde_json::json!({
            "fixture_revision": 2,
            "buffer_bytes": len + 1,
            "history_payload_bytes": history_payload_bytes,
            "history_entries": history_entries,
            "history_retention": "unbounded",
            "inserted_bytes": 1,
            "insert_offset": at,
            "synchronous": "FULL",
            "io_scope": "process write_bytes delta; includes WAL and automatic checkpoints, not physical device traffic",
        }),
        || autosave(store, tabs, at, history_entries),
    );
}

/// One profiled autosave and its phase timings.
fn autosave(
    store: &SessionStore,
    tabs: &[WorkspaceTab],
    at: usize,
    history_entries: usize,
) -> StepOutcome {
    let start = Instant::now();
    let profile = store
        .persist_profiled(tabs, 0, 16.0, false)
        .expect("autosave");
    let mut outcome = StepOutcome::items_with_manifest(1, Some(profile.manifest_size_bytes));
    outcome.result_label = format!("one-character save at {at}; {history_entries} history entries");
    outcome.phase_elapsed_ns = serde_json::json!({
        "save_ns": start.elapsed().as_nanos(),
        "snapshot_capture_ns": profile.snapshot_capture_ns,
        "manifest_serialize_ns": profile.manifest_serialize_ns,
        "history_prepare_ns":profile.history_prepare_ns,
        "content_prepare_ns":profile.content_prepare_ns,
        "history_write_ns":profile.history_write_ns,
        "content_write_ns":profile.content_write_ns,
        "layout_write_ns":profile.layout_write_ns,
        "commit_ns":profile.commit_ns,
        "transaction_committed":profile.transaction_committed,
        "file_write_ns": profile.snapshot_write_ns + profile.manifest_write_ns,
    });
    outcome
}

/// The reopened session holds the same text and the whole history.
fn verify_reopened(root: &std::path::Path, tabs: &[WorkspaceTab]) {
    let restored = SessionStore::new(root.to_path_buf())
        .load()
        .expect("verify reopened session")
        .expect("session");
    assert_eq!(
        restored.tabs[0].buffers.buffer.text(),
        tabs[0].buffers.buffer.text()
    );
    assert_eq!(
        restored.tabs[0]
            .buffers
            .buffer
            .document()
            .operation_undo_depth(),
        1034
    );
}

#[cfg(test)]
mod tests {
    use super::{BufferState, SessionStore, WorkspaceTab};

    #[test]
    fn an_autosave_reports_its_phase_timings() {
        let root = tempfile::tempdir().unwrap();
        let store = SessionStore::new(root.path().to_path_buf());
        let mut buffer = BufferState::new("small".into(), super::fixture(4096), None);
        super::insert(&mut buffer, 10, "x");
        let tabs = vec![WorkspaceTab::new(buffer)];
        let outcome = super::autosave(&store, &tabs, 10, 2);
        assert_eq!(outcome.result_value, 1);
        assert!(outcome.manifest_size_bytes.is_some());
        assert_eq!(
            outcome.result_label,
            "one-character save at 10; 2 history entries"
        );
        let phases: Vec<_> = outcome
            .phase_elapsed_ns
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        // The performance lens compares these fields across commits.
        assert_eq!(
            phases,
            [
                "commit_ns",
                "content_prepare_ns",
                "content_write_ns",
                "file_write_ns",
                "history_prepare_ns",
                "history_write_ns",
                "layout_write_ns",
                "manifest_serialize_ns",
                "save_ns",
                "snapshot_capture_ns",
                "transaction_committed",
            ]
        );
        assert_eq!(outcome.phase_elapsed_ns["transaction_committed"], true);
    }
}
