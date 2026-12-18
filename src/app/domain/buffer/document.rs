mod fence_log;
mod history_ops;
mod reference_edits;
mod replace;
use fence_log::FenceInserted;
pub(crate) use fence_log::{FenceEditsTaken, FenceLogWatch};
pub(crate) use history_ops::HistorySnapshot;
#[cfg(test)]
pub(crate) use replace::fault_injection;
use replace::validate_replacements;
mod tree_ops;
use tree_ops::replay_span_count;

use super::PersistentVector;
use super::history::{OperationDirection, TextDocumentEditOperation, TextHistoryApplyError};
use super::next_text_history_global_seq;
use super::{
    ByteSpan, DocumentSnapshot, LineEndingStyle, PersistedHistoryEntry, PieceHistoryEdit,
    PieceHistoryEntry, PieceSource, PieceTreeLite, TextDocumentOperationRecord, TextHistoryBudget,
    fingerprint_parts, platform_default_line_ending,
};
use crate::app::capacity_metrics;
use crate::app::domain::{CursorRange, buffer::OperationRecord};
use std::borrow::Cow;
use std::io;
use std::ops::Range;
use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::time::Instant;

pub(crate) type TextReplacements<'a> = &'a [(Range<usize>, String)];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextReplacementError {
    InvalidRange,
    OutOfBounds,
    NotDescending,
    OverlappingRanges,
    StorageUnreadable,
    BulkRefused,
}

pub struct TextDocument {
    identity: u64,
    content: TextDocumentContentState,
    history: TextDocumentHistoryState,
}

/// A live document's identity and text generation, independent of view-anchor COW.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DocumentRevision {
    identity: u64,
    generation: u64,
}

/// Validity of a history action or cache, including replacement documents and
/// history-only changes. Text generations alone can repeat during replay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HistoryToken {
    document: DocumentRevision,
    history: u64,
}

fn next_document_identity() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl Clone for TextDocument {
    fn clone(&self) -> Self {
        // A clone is independently editable; replacing a buffer with it must
        // invalidate outstanding actions even if generations happen to match.
        Self {
            identity: next_document_identity(),
            content: self.content.clone(),
            history: self.history.clone(),
        }
    }
}

#[derive(Clone)]
pub(super) struct TextDocumentContentState {
    pub(super) piece_tree: Arc<PieceTreeLite>,
    pub(super) preferred_line_ending: LineEndingStyle,
    /// Present only while Markdown is on; see `fence_log`.
    pub(super) fence_log: Option<Box<fence_log::FenceEditLog>>,
}

impl TextDocumentContentState {
    fn new(text: String, preferred_line_ending: LineEndingStyle) -> Self {
        Self {
            piece_tree: Arc::new(PieceTreeLite::from_string(text)),
            preferred_line_ending,
            fence_log: None,
        }
    }
}

#[derive(Clone)]
pub(super) struct TextDocumentHistoryState {
    pub(super) entries: PersistentVector<PieceHistoryEntry>,
    pub(super) tree: super::edit_tree::EditTree,
    pub(super) byte_usage: usize,
    pub(super) next_id: u64,
    pub(super) revision_counter: u64,
    pub(super) budget: TextHistoryBudget,
    pub(super) latest_operation_record: Option<TextDocumentOperationRecord>,
    pub(super) latest_update_at: Option<Instant>,
}

impl Default for TextDocumentHistoryState {
    fn default() -> Self {
        Self {
            entries: PersistentVector::default(),
            tree: super::edit_tree::EditTree::default(),
            byte_usage: 0,
            next_id: 1,
            revision_counter: 0,
            budget: TextHistoryBudget::default(),
            latest_operation_record: None,
            latest_update_at: None,
        }
    }
}

impl TextDocument {
    pub(crate) fn import_utf8_text(
        text: &str,
        context: &crate::app::services::chunk_store::ImportContext,
    ) -> io::Result<Self> {
        Ok(Self::from_imported_tree(PieceTreeLite::import_utf8_text(
            text, context,
        )?))
    }

    pub(crate) fn import_utf8_file(
        path: &Path,
        offset: u64,
        context: &crate::app::services::chunk_store::ImportContext,
    ) -> io::Result<(Self, super::StreamedTextInspection)> {
        let (piece_tree, inspection) = PieceTreeLite::import_utf8_file(path, offset, context)?;
        Ok((Self::from_imported_tree(piece_tree), inspection))
    }

    /// A new document over imported text, with that text as its initial history.
    fn from_imported_tree(piece_tree: PieceTreeLite) -> Self {
        let mut document = Self {
            identity: next_document_identity(),
            content: TextDocumentContentState {
                piece_tree: Arc::new(piece_tree),
                preferred_line_ending: platform_default_line_ending(),
                fence_log: None,
            },
            history: TextDocumentHistoryState::default(),
        };
        document.record_initial_content();
        document
    }
    pub fn bind_store(
        &mut self,
        store: crate::app::services::chunk_store::ChunkStoreHandle,
    ) -> io::Result<()> {
        if self
            .piece_tree()
            .store()
            .is_some_and(|current| current.epoch().id == store.epoch().id)
        {
            return Ok(());
        }
        self.piece_tree_mut().bind_store(store)
    }

    pub(crate) fn set_bulk_intake(&mut self, enabled: bool) {
        self.piece_tree_mut().set_bulk_intake(enabled);
    }
    #[must_use]
    pub fn new(text: String) -> Self {
        Self::with_preferred_line_ending(text, platform_default_line_ending())
    }

    #[must_use]
    pub fn with_preferred_line_ending(
        text: String,
        preferred_line_ending: LineEndingStyle,
    ) -> Self {
        let mut document = Self {
            identity: next_document_identity(),
            content: TextDocumentContentState::new(text, preferred_line_ending),
            history: TextDocumentHistoryState::default(),
        };
        document.record_initial_content();
        document
    }

    /// Extract the full text content as a new String from the piece tree.
    pub fn try_extract_text(&self) -> io::Result<String> {
        let mut text = String::with_capacity(self.piece_tree().metrics().bytes);
        for span in self
            .piece_tree()
            .try_spans_for_range(0..self.piece_tree().len_chars())
        {
            text.push_str(&span?.text);
        }
        capacity_metrics::record_full_text_flatten(text.len());
        Ok(text)
    }

    /// Infallible access for callers that already hold a complete text pin.
    #[must_use]
    pub fn extract_text(&self) -> String {
        let text = self.content.piece_tree.extract_text();
        capacity_metrics::record_full_text_flatten(text.len());
        text
    }

    #[must_use]
    pub fn piece_tree(&self) -> &PieceTreeLite {
        self.content.piece_tree.as_ref()
    }

    /// Mutable access to the underlying piece tree. Used by view code to
    /// create/release stable anchors. Triggers `Arc::make_mut`, which clones
    /// the tree if it is currently shared (e.g. by an undo snapshot) — that
    /// is the intended copy-on-write behavior; the view's anchors must live
    /// on the new clone, not the snapshot.
    pub fn piece_tree_mut(&mut self) -> &mut PieceTreeLite {
        Arc::make_mut(&mut self.content.piece_tree)
    }

    /// Identity plus text generation, without copying text or runtime anchors.
    #[must_use]
    pub(crate) fn revision_key(&self) -> DocumentRevision {
        DocumentRevision {
            identity: self.identity,
            generation: self.content.piece_tree.generation(),
        }
    }

    #[must_use]
    pub fn snapshot(&self) -> DocumentSnapshot {
        DocumentSnapshot::from_shared(self.content.piece_tree.clone())
    }

    /// Hash decoded text in bounded pieces, without a full-document allocation.
    pub(crate) fn try_content_digest(&self) -> io::Result<String> {
        self.snapshot().try_content_digest()
    }

    #[must_use]
    pub fn operation_undo_depth(&self) -> usize {
        self.history.tree.position()
    }

    #[must_use]
    pub fn operation_redo_depth(&self) -> usize {
        self.history.tree.route().len() - self.history.tree.position()
    }

    #[must_use]
    pub fn latest_operation_record(&self) -> Option<&TextDocumentOperationRecord> {
        self.history.latest_operation_record.as_ref()
    }

    pub fn clear_operation_history(&mut self) {
        let revision = self.history.revision_counter;
        self.history = TextDocumentHistoryState::default();
        self.history.revision_counter = revision.wrapping_add(1);
        self.record_initial_content();
        let spans = self
            .history
            .entries
            .iter()
            .flat_map(|e| e.edits.iter().flat_map(PieceHistoryEdit::spans))
            .collect::<Vec<_>>();
        self.piece_tree_mut().retain_reachable_storage(&spans);
    }

    #[must_use]
    pub fn history_entries(&self) -> &PersistentVector<PieceHistoryEntry> {
        &self.history.entries
    }

    #[must_use]
    pub fn history_revision_counter(&self) -> u64 {
        self.history.revision_counter
    }

    pub(crate) fn history_token(&self) -> HistoryToken {
        HistoryToken {
            document: self.revision_key(),
            history: self.history.revision_counter,
        }
    }

    fn advance_history_revision(&mut self) {
        self.history.revision_counter = self.history.revision_counter.wrapping_add(1);
    }

    #[must_use]
    pub fn history_byte_usage(&self) -> usize {
        self.history.byte_usage
    }

    pub fn set_history_budget(&mut self, budget: TextHistoryBudget) {
        self.history.budget = budget.sanitized();
    }

    #[must_use]
    #[cfg(test)]
    pub fn exported_history(&self) -> Vec<PersistedHistoryEntry> {
        self.try_exported_history().unwrap()
    }

    pub fn try_exported_history(&self) -> io::Result<Vec<PersistedHistoryEntry>> {
        let snapshot = self.history_snapshot();
        (0..snapshot.len())
            .map(|index| snapshot.entry(index))
            .collect()
    }

    pub fn restore_exported_history(&mut self, entries: Vec<PersistedHistoryEntry>) -> bool {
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
        let Some(tree) = super::edit_tree::EditTree::restore(
            entries.iter().map(|e| (e.id, e.parent_id)),
            now,
            tip,
        ) else {
            return false;
        };
        let Some(root_tree) = super::edit_tree::EditTree::restore(tree.links(), 0, tip) else {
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

    pub fn set_preferred_line_ending(&mut self, preferred_line_ending: LineEndingStyle) {
        self.content.preferred_line_ending = preferred_line_ending;
    }

    pub fn replace_text(&mut self, text: String) {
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

    pub fn undo_last_operation(&mut self) -> Option<CursorRange> {
        self.replay_last_operation(OperationDirection::Undo)
    }

    pub fn redo_last_operation(&mut self) -> Option<CursorRange> {
        self.replay_last_operation(OperationDirection::Redo)
    }

    // --- Native editor direct mutation API ---

    #[must_use]
    pub fn preferred_line_ending_str(&self) -> &str {
        self.content.preferred_line_ending.as_str()
    }

    #[must_use]
    pub fn byte_spans_for_range(&self, char_range: Range<usize>) -> Vec<ByteSpan> {
        self.content
            .piece_tree
            .reference_spans(char_range)
            .expect("text ranges must be preflighted before mutation")
    }

    /// Push a native operation record for undo/redo.
    pub fn push_edit_operation(&mut self, record: OperationRecord) {
        self.push_edit_operation_with_source(record, PieceSource::Edit);
    }

    pub fn push_edit_operation_with_source(
        &mut self,
        record: OperationRecord,
        source: PieceSource,
    ) {
        let converted = TextDocumentOperationRecord {
            previous_selection: record.previous_cursor,
            next_selection: record.next_cursor,
            edits: record.edits,
        };
        self.push_operation_record(converted, source);
    }

    fn fingerprint_for_history_edits(&self, edits: &[PieceHistoryEdit]) -> u64 {
        // Persistence joins deleted spans into one payload. Hash logical payloads
        // rather than storage boundaries so recovery and compaction agree.
        fingerprint_parts(edits.iter().flat_map(|edit| {
            let deleted = match edit.deleted_spans() {
                [] => None,
                [span] => Some(self.content.piece_tree.text_for_span(*span)),
                spans => Some(super::PieceTreeText::owned(self.text_for_spans(spans))),
            };
            let inserted = edit
                .inserted_span()
                .map(|span| self.content.piece_tree.text_for_span(span));
            deleted.into_iter().chain(inserted)
        }))
    }

    #[cfg(test)]
    fn visible_generation(&self) -> u64 {
        self.content.piece_tree.generation()
    }
}

#[cfg(test)]
mod tests;

impl TextDocument {
    /// One durable sequence joins all per-file edits to their replace activity.
    pub(crate) fn stamp_search_operation(&mut self, operation: u64) {
        if let Some(entry) = self.history.entries.last_mut() {
            entry.global_seq = operation;
        }
        self.history.latest_update_at = None;
    }
}

impl TextDocument {
    pub(crate) fn replace_char_ranges_with_undo(
        &mut self,
        replacements: TextReplacements<'_>,
        previous_selection: CursorRange,
        next_selection: CursorRange,
    ) -> Result<(), TextReplacementError> {
        self.replace_char_ranges_with_source(
            replacements,
            previous_selection,
            next_selection,
            PieceSource::SearchReplace,
        )
    }

    pub(crate) fn replace_char_ranges_with_source(
        &mut self,
        replacements: TextReplacements<'_>,
        previous_selection: CursorRange,
        next_selection: CursorRange,
        source: PieceSource,
    ) -> Result<(), TextReplacementError> {
        let line_ending = self.content.preferred_line_ending;
        self.replace_char_ranges(
            replacements,
            (previous_selection, next_selection),
            source,
            Some(line_ending),
        )
    }

    /// As [`Self::replace_char_ranges_with_source`], but the text goes in
    /// exactly as given, line endings included (a grid table's row commands
    /// keep the line ending of the rows they edit). For small edits only:
    /// replacements large enough to be stored as references are refused.
    pub(crate) fn replace_char_ranges_exact_with_source(
        &mut self,
        replacements: TextReplacements<'_>,
        previous_selection: CursorRange,
        next_selection: CursorRange,
        source: PieceSource,
    ) -> Result<(), TextReplacementError> {
        self.replace_char_ranges(
            replacements,
            (previous_selection, next_selection),
            source,
            None,
        )
    }

    /// Replaces each of `edits` (char ranges in descending order, which do not
    /// overlap) with its text exactly as given, and records them as one undo
    /// operation from `previous` to `next`. All of it happens, or nothing does
    /// and `false` is returned (the text cannot be read).
    pub(crate) fn replace_ranges_exact_with_undo(
        &mut self,
        edits: &mut [(Range<usize>, Cow<'_, str>)],
        (previous, next): (CursorRange, CursorRange),
        source: PieceSource,
    ) -> bool {
        if self.piece_tree().read_fault().is_some() {
            return false;
        }
        let Ok(pin) = self.pin_ranges(edits.iter().map(|(range, _)| range.clone())) else {
            return false;
        };
        let mut record = TextDocumentOperationRecord {
            previous_selection: previous,
            next_selection: next,
            edits: Vec::with_capacity(edits.len()),
        };
        for (range, text) in edits {
            let edit = self.replace_pinned(range.clone(), std::mem::take(text), source, &pin);
            record.edits.push(edit);
        }
        self.record_applied_operation(record, source);
        true
    }

    pub(crate) fn validate_char_replacements(
        &self,
        replacements: TextReplacements<'_>,
    ) -> Result<(), TextReplacementError> {
        validate_replacements(replacements, self.content.piece_tree.len_chars())
    }

    /// Insert text directly via piece tree.
    pub fn insert_direct(&mut self, char_index: usize, text: &str) {
        self.insert_raw_text_with_source(text, char_index, PieceSource::Edit);
    }

    pub fn insert_direct_with_source(
        &mut self,
        char_index: usize,
        text: &str,
        source: PieceSource,
    ) {
        self.insert_raw_text_with_source(text, char_index, source);
    }

    /// Delete a char range directly via piece tree.
    pub fn delete_char_range_direct(&mut self, char_range: Range<usize>) {
        self.delete_char_range_internal(char_range);
    }
}

impl TextDocument {
    pub(crate) fn history_step_target(&self, undo: bool) -> Option<u64> {
        if undo {
            self.history.tree.parent(self.history.tree.now())
        } else {
            self.history.tree.redo_target()
        }
    }

    pub(crate) fn history_needs_preparation(&self, target: u64) -> bool {
        let Some(transition) = self.history.tree.navigation(target) else {
            return false;
        };
        if transition.undo.len() + transition.redo.len() > 256 {
            return true;
        }
        let mut cost = 0usize;
        transition
            .undo
            .iter()
            .chain(&transition.redo)
            .filter_map(|id| {
                let index = self
                    .history
                    .entries
                    .binary_search_by_key(id, |e| e.id)
                    .ok()?;
                Some(&self.history.entries[index])
            })
            .any(|entry| {
                cost = cost.saturating_add(entry.byte_cost());
                replay_span_count(entry) > 256 || cost >= 256 * 1024
            })
    }

    #[must_use]
    pub fn history_now(&self) -> u64 {
        self.history.tree.now()
    }

    #[must_use]
    pub fn history_tip(&self) -> u64 {
        self.history.tree.tip()
    }

    #[must_use]
    pub fn history_route(&self) -> &[u64] {
        self.history.tree.route()
    }

    pub(crate) fn history_structure_key(&self) -> (u64, usize, u64) {
        (
            self.identity,
            self.history.entries.len(),
            self.history.entries.last().map_or(0, |entry| entry.id),
        )
    }

    pub(crate) fn is_on_history_route(&self, node: u64) -> bool {
        self.history.tree.is_on_route(node)
    }

    pub(crate) fn is_history_node_applied(&self, node: u64) -> bool {
        self.history.tree.is_applied(node)
    }

    pub fn seal_history_group(&mut self) {
        self.history.latest_update_at = None;
    }

    #[must_use]
    pub fn last_edit(&self) -> (u64, u64) {
        self.history
            .entries
            .iter()
            .rev()
            .find(|e| e.summary != "Initial contents")
            .map_or((0, 0), |e| (e.edited_at, e.global_seq))
    }

    /// Replay into copy-on-write content and publish the position only on success.
    /// The history tree and all branch payloads remain untouched during validation.
    pub(crate) fn navigate_history(
        &mut self,
        target: u64,
    ) -> Result<CursorRange, TextHistoryApplyError> {
        let transition = self
            .history
            .tree
            .navigation(target)
            .ok_or(TextHistoryApplyError::OutOfBounds)?;
        if target == self.history.tree.now() {
            return Ok(self
                .history
                .entries
                .binary_search_by_key(&target, |e| e.id)
                .ok()
                .map_or(CursorRange::default(), |index| {
                    self.history.entries[index].next_selection
                }));
        }
        let original = self.content.clone();
        let mut selection = CursorRange::default();
        let mut latest_record = None;
        let result = (|| {
            for (id, direction) in transition
                .undo
                .iter()
                .map(|id| (*id, OperationDirection::Undo))
                .chain(
                    transition
                        .redo
                        .iter()
                        .map(|id| (*id, OperationDirection::Redo)),
                )
            {
                let (next, record) = self.replay_history_node(id, direction)?;
                selection = next;
                latest_record = record;
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.content = original;
            return Err(error);
        }
        for &id in &transition.undo {
            if let Ok(index) = self.history.entries.binary_search_by_key(&id, |e| e.id) {
                self.history.entries[index].flags.undone = true;
            }
        }
        for &id in &transition.redo {
            if let Ok(index) = self.history.entries.binary_search_by_key(&id, |e| e.id) {
                self.history.entries[index].flags.undone = false;
            }
        }
        self.history.tree.commit(transition);
        self.history.latest_operation_record = latest_record;
        self.seal_history_group();
        self.advance_history_revision();
        Ok(selection)
    }

    #[cfg(test)]
    pub(crate) fn replace_exact_with_history(&mut self, text: &str) {
        self.replace_exact_with_history_source(text, PieceSource::Load);
    }

    /// The loaded state becomes installed after its Opened observation. Updating
    /// only ordering metadata keeps the stable node identity and its read timestamp.
    pub(crate) fn order_external_edit_after_open(&mut self, node: u64) {
        let Some(index) = self.history.entries.len().checked_sub(1) else {
            return;
        };
        let entry = &mut self.history.entries[index];
        if entry.id == node && entry.source == PieceSource::External {
            entry.global_seq = next_text_history_global_seq();
            self.advance_history_revision();
        }
    }
}
