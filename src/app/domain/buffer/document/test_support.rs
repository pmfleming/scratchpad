//! History round trips and edits that only tests drive.
use super::{TextDocument, next_document_identity};
use crate::app::domain::CursorRange;
use crate::app::domain::buffer::history::test_support::restore_cursor_range;
use crate::app::domain::buffer::{
    OperationRecord, PersistedHistoryEdit, PersistedHistoryEntry, PieceHistoryEdit,
    PieceHistoryEdits, PieceHistoryEntry, PieceSource, PieceTreeLite, fingerprint_parts,
    register_text_history_global_seq,
};
use crate::app::domain::buffer::{TextDocumentEditOperation, TextDocumentOperationRecord};
use std::sync::Arc;

impl TextDocument {
    #[must_use]
    pub(crate) fn history_revision_counter(&self) -> u64 {
        self.history.revision_counter
    }

    #[must_use]
    pub(crate) fn exported_history(&self) -> Vec<PersistedHistoryEntry> {
        self.try_exported_history().unwrap()
    }

    pub(crate) fn restore_exported_history(&mut self, entries: Vec<PersistedHistoryEntry>) -> bool {
        if entries.is_empty() {
            return true;
        }
        if entries
            .iter()
            .any(|entry| entry.id == u64::MAX || !entry.payloads_valid())
            || entries.iter().filter(|entry| entry.current).count() > 1
            || entries.iter().filter(|entry| entry.selected_tip).count() > 1
        {
            return false;
        }
        let now = entries.iter().find(|e| e.current).map_or(0, |e| e.id);
        let tip = entries.iter().find(|e| e.selected_tip).map_or(0, |e| e.id);
        let Some(tree) = crate::app::domain::buffer::edit_tree::EditTree::restore(
            entries.iter().map(|e| (e.id, e.parent_id)),
            now,
            tip,
        ) else {
            return false;
        };
        let Some(root_tree) =
            crate::app::domain::buffer::edit_tree::EditTree::restore(tree.links(), 0, tip)
        else {
            return false;
        };
        let original_content = self.content.clone();
        self.content.piece_tree = Arc::new(PieceTreeLite::from_string(String::new()));
        let original_history = std::mem::take(&mut self.history);
        self.history.budget = original_history.budget;
        self.history.byte_usage = 0;
        self.history.latest_update_at = None;
        self.history.tree = root_tree;
        for persisted in entries {
            let entry = self.import_history_entry(persisted);
            self.history.byte_usage += entry.byte_cost();
            self.history.entries.push(entry);
        }
        self.history.next_id = self.history.entries.last().map_or(1, |e| e.id + 1);
        if self.navigate_history(now).is_err() {
            self.content = original_content;
            self.history = original_history;
            return false;
        }
        self.refresh_tree_flags();
        self.identity = next_document_identity();
        self.advance_history_revision();
        self.record_fence_rescan_from(0);
        true
    }

    pub(crate) fn replace_text(&mut self, text: String) {
        let store = self.piece_tree().store().cloned();
        self.identity = next_document_identity();
        self.content.piece_tree = Arc::new(PieceTreeLite::from_string(text));
        self.record_fence_rescan_from(0);
        if let Some(store) = store
            && let Err(cause) = self.bind_store(store)
        {
            log::warn!("Text binding failed after replacement; text remains in RAM: {cause}");
        }
        self.clear_operation_history();
    }

    /// Push a native operation record for undo/redo.
    pub(crate) fn push_edit_operation(&mut self, record: OperationRecord) {
        self.push_edit_operation_with_source(record, PieceSource::Edit);
    }

    fn fingerprint_for_history_edits(&self, edits: &[PieceHistoryEdit]) -> u64 {
        // Persistence joins deleted spans into one payload. Hash logical payloads
        // rather than storage boundaries so recovery and compaction agree.
        fingerprint_parts(edits.iter().flat_map(|edit| {
            let deleted = match edit.deleted_spans() {
                [] => None,
                [span] => Some(self.content.piece_tree.text_for_span(*span)),
                spans => Some(crate::app::domain::buffer::PieceTreeText::owned(
                    self.text_for_spans(spans),
                )),
            };
            let inserted = edit
                .inserted_span()
                .map(|span| self.content.piece_tree.text_for_span(span));
            deleted.into_iter().chain(inserted)
        }))
    }

    pub(super) fn visible_generation(&self) -> u64 {
        self.content.piece_tree.generation()
    }

    pub(crate) fn replace_exact_with_history(&mut self, text: &str) {
        self.replace_exact_with_history_source(text, PieceSource::Load);
    }

    pub(in crate::app::domain::buffer::document) fn import_history_entry(
        &mut self,
        persisted: PersistedHistoryEntry,
    ) -> PieceHistoryEntry {
        let all_payloads = persisted.has_all_payloads();
        let edits = persisted
            .edits
            .into_iter()
            .map(|edit| self.import_history_edit(edit, persisted.source))
            .collect::<PieceHistoryEdits>();
        let restored_fingerprint = self.fingerprint_for_history_edits(&edits);
        let mut flags = persisted.flags;
        flags.replayable &= all_payloads && restored_fingerprint == persisted.fingerprint;
        register_text_history_global_seq(persisted.global_seq);
        PieceHistoryEntry {
            id: persisted.id,
            parent_id: persisted.parent_id,
            edited_at: persisted.edited_at,
            global_seq: persisted.global_seq,
            source: persisted.source,
            summary: persisted.summary,
            edits,
            flags,
            previous_selection: restore_cursor_range(persisted.previous_selection),
            next_selection: restore_cursor_range(persisted.next_selection),
        }
    }

    fn import_history_edit(
        &mut self,
        edit: PersistedHistoryEdit,
        source: PieceSource,
    ) -> PieceHistoryEdit {
        let tree = Arc::make_mut(&mut self.content.piece_tree);
        edit.into_piece(|text| tree.append_history_text(text, source))
    }

    pub(crate) fn replace_exact_with_history_source(
        &mut self,
        text: &str,
        source: PieceSource,
    ) -> bool {
        if self.piece_tree().read_fault().is_some() {
            return false;
        }
        let Ok(_pin) = self
            .piece_tree()
            .pin_range(0..self.piece_tree().len_chars())
        else {
            return false;
        };
        let before = self.extract_text();
        if before == text {
            return true;
        }
        self.seal_history_group();
        let deleted_spans = self.byte_spans_for_range(0..self.piece_tree().len_chars());
        self.delete_char_range_direct(0..self.piece_tree().len_chars());
        self.insert_direct_with_source(0, text, source);
        self.push_operation_record(
            TextDocumentOperationRecord {
                previous_selection: CursorRange::default(),
                next_selection: CursorRange::default(),
                edits: vec![TextDocumentEditOperation {
                    start_char: 0,
                    deleted_text: before,
                    inserted_text: text.into(),
                    deleted_spans,
                }],
            },
            source,
        );
        self.seal_history_group();
        true
    }
}
