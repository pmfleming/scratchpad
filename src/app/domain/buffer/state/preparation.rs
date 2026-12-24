//! Bulk text is normalized, edited, measured, and sealed on the path lane.
use super::{BufferState, TextDocument, TextFormatMetadata};
use crate::app::capacity_metrics::{PreparationPhase, record_preparation};
use crate::app::domain::buffer::{
    BufferTextMetadata, DocumentSnapshot, HistoryToken, PieceSource, metadata_after_replacements,
    normalize_inserted_text_line_endings, try_analyze_piece_tree_text,
};
use crate::app::domain::{CharCursor, CursorRange};
use std::{
    io,
    ops::Range,
    sync::{Arc, Mutex},
    time::Instant,
};
pub(crate) const BULK_TEXT_BYTES: usize = 256 * 1024;
#[derive(Clone)]
pub(crate) struct Preparation(Arc<Mutex<Option<PrepareTextRequest>>>);
type EditTransform = Box<
    dyn FnOnce() -> io::Result<(
            TextDocument,
            TextFormatMetadata,
            CursorRange,
            Vec<(Range<usize>, usize)>,
        )> + Send,
>;
pub(crate) struct PrepareTextRequest {
    transform: Option<(bool, bool, EditTransform)>,
    copy_metadata: Option<BufferTextMetadata>,
    base: HistoryToken,
    document: TextDocument,
    format: TextFormatMetadata,
    replacements: Vec<(Range<usize>, String)>,
    history_target: Option<u64>,
    event: super::TextHistoryEvent,
    previous: CursorRange,
    next: Option<CursorRange>,
    source: PieceSource,
    origin_view: Option<u64>,
    /// Text pasted into one grid-table cell: converted with
    /// `markdown::cell_text` instead of having its line endings normalised.
    cell_text: bool,
}
pub(crate) struct PreparedText {
    pub(crate) changes_document: bool,
    base: HistoryToken,
    pub(crate) document: TextDocument,
    pub(crate) format: TextFormatMetadata,
    pub(crate) metadata: BufferTextMetadata,
    pub(crate) selection: CursorRange,
    pub(crate) origin_view: Option<u64>,
    pub(crate) previous: CursorRange,
    changes: Vec<(Range<usize>, usize)>,
    event: super::TextHistoryEvent,
}
impl PrepareTextRequest {
    pub(crate) fn prepare_with_store(
        mut self,
        store: Option<crate::app::services::chunk_store::ChunkStoreHandle>,
    ) -> io::Result<PreparedText> {
        let binding = Instant::now();
        if let Some(store) = store {
            if self.adds_text() {
                store.check_bulk_capacity(
                    self.replacements.iter().map(|(_, text)| text.len()).sum(),
                )?;
            }
            self.document.set_bulk_intake(true);
            self.document.bind_store(store)?;
        }
        record_preparation(PreparationPhase::Bind, binding.elapsed());
        self.prepare()
    }
    fn adds_text(&self) -> bool {
        self.replacements.iter().any(|(_, text)| !text.is_empty())
            || self.transform.as_ref().is_some_and(|(_, adds, _)| *adds)
    }
    pub(crate) fn prepare(mut self) -> io::Result<PreparedText> {
        let total = Instant::now();
        let adds_text = self.adds_text();
        let normalization = Instant::now();
        self.normalize_replacements();
        record_preparation(PreparationPhase::Normalize, normalization.elapsed());
        let replacement_base = (self.transform.is_none() && self.history_target.is_none())
            .then(|| self.document.snapshot());
        let mutation = Instant::now();
        let edit = self.apply_edit()?;
        self.finish_intake(adds_text)?;
        self.document.piece_tree_mut().clear_anchors();
        record_preparation(PreparationPhase::Mutate, mutation.elapsed());
        let inspection = Instant::now();
        let metadata = self.measure(replacement_base, edit.changes_document)?;
        record_preparation(PreparationPhase::Inspect, inspection.elapsed());
        let changes = edit.changes.unwrap_or_else(|| {
            self.replacements
                .iter()
                .map(|(range, text)| (range.clone(), text.chars().count()))
                .collect()
        });
        let prepared = PreparedText {
            base: self.base,
            changes_document: edit.changes_document,
            event: self.event,
            document: self.document,
            format: self.format,
            metadata,
            selection: edit.selection,
            origin_view: self.origin_view,
            previous: self.previous,
            changes,
        };
        record_preparation(PreparationPhase::Total, total.elapsed());
        Ok(prepared)
    }
    /// Rewrites inserted text to the document's line endings (text for a
    /// table cell: to one line, pipes escaped), keeping already-conforming
    /// strings untouched.
    fn normalize_replacements(&mut self) {
        for (_, text) in &mut self.replacements {
            let normalized = if self.cell_text {
                crate::app::domain::markdown::cell_text(text)
            } else {
                normalize_inserted_text_line_endings(
                    text,
                    self.format.preferred_line_ending_style(),
                )
            };
            if matches!(normalized, std::borrow::Cow::Owned(_)) {
                *text = normalized.into_owned();
            }
        }
    }
    /// Runs the queued transform, history navigation or replacements.
    fn apply_edit(&mut self) -> io::Result<AppliedEdit> {
        if let Some((changes_document, _, transform)) = self.transform.take() {
            let (document, format, selection, changes) = std::panic::catch_unwind(
                std::panic::AssertUnwindSafe(transform),
            )
            .map_err(|_| io::Error::other("Text became unreadable while preparing the edit"))??;
            self.document = document;
            self.format = format;
            return Ok(AppliedEdit {
                selection,
                changes_document,
                changes: Some(changes),
            });
        }
        let selection = if let Some(target) = self.history_target {
            self.document.navigate_history(target).map_err(|cause| {
                io::Error::other(format!("Could not prepare history: {cause:?}"))
            })?
        } else {
            self.apply_replacements()?
        };
        Ok(AppliedEdit {
            selection,
            changes_document: true,
            changes: None,
        })
    }
    fn apply_replacements(&mut self) -> io::Result<CursorRange> {
        let next = self.next.unwrap_or_else(|| {
            let (range, text) = &self.replacements[0];
            CursorRange::one(CharCursor::new(range.start + text.chars().count()))
        });
        self.document.set_bulk_intake(true);
        self.document
            .replace_char_ranges_with_source(&self.replacements, self.previous, next, self.source)
            .map_err(|cause| {
                if cause == crate::app::domain::buffer::TextReplacementError::BulkRefused {
                    return io::Error::other("Memory limit reached. Large paste or replacement refused; current text was kept.");
                }
                io::Error::other(
                    self.document
                        .piece_tree()
                        .intake_error()
                        .unwrap_or_else(|| format!("Could not prepare text: {cause:?}")),
                )
            })?;
        Ok(next)
    }
    /// Ends bulk intake and rejects text the store refused or could not read.
    fn finish_intake(&mut self, adds_text: bool) -> io::Result<()> {
        self.document.set_bulk_intake(false);
        if let Some(cause) = self.document.piece_tree().intake_error() {
            return Err(io::Error::other(cause));
        }
        if adds_text && let Some(store) = self.document.piece_tree().store() {
            store.check_bulk_capacity(0)?;
        }
        if self.document.piece_tree().read_fault().is_some() {
            return Err(io::Error::other(
                "Text became unreadable during preparation",
            ));
        }
        Ok(())
    }
    /// Metadata for the edited text. Plain replacements update the metadata of
    /// the snapshot they started from instead of rescanning the document.
    fn measure(
        &mut self,
        replacement_base: Option<DocumentSnapshot>,
        changes_document: bool,
    ) -> io::Result<BufferTextMetadata> {
        if let Some(base) = replacement_base {
            return metadata_after_replacements(
                base.piece_tree(),
                &self.replacements,
                &mut self.format,
            );
        }
        if changes_document {
            return Ok(
                try_analyze_piece_tree_text(self.document.piece_tree(), &mut self.format)?.metadata,
            );
        }
        Ok(self.copy_metadata.take().expect("copy metadata captured"))
    }
}
#[cfg(test)]
impl PrepareTextRequest {
    /// The queued texts, for tests that check how they were handed over.
    pub(crate) fn replacement_texts(&self) -> impl Iterator<Item = &String> {
        self.replacements.iter().map(|(_, text)| text)
    }
}
/// The outcome of the mutation step of a preparation.
struct AppliedEdit {
    selection: CursorRange,
    changes_document: bool,
    /// Change ranges reported by a transform; replacements derive their own.
    changes: Option<Vec<(Range<usize>, usize)>>,
}
impl BufferState {
    pub(crate) fn queue_edit_transform(
        &mut self,
        previous: CursorRange,
        origin_view: u64,
        changes_document: bool,
        adds_text: bool,
        transform: impl FnOnce() -> io::Result<(
            TextDocument,
            TextFormatMetadata,
            CursorRange,
            Vec<(Range<usize>, usize)>,
        )> + Send
        + 'static,
    ) -> bool {
        if self.is_preparing_text() || self.is_loading_preview {
            return false;
        }
        let metadata = BufferTextMetadata {
            line_count: self.line_count(),
            artifact_summary: self.artifact_summary.clone(),
            preferred_line_ending: self.format.preferred_line_ending,
            has_non_compliant_characters: self.has_non_compliant_characters,
        };
        let request = PrepareTextRequest {
            cell_text: false,
            base: self.document.history_token(),
            document: self.document.clone(),
            format: self.format.clone(),
            transform: Some((changes_document, adds_text, Box::new(transform))),
            copy_metadata: Some(metadata),
            replacements: Vec::new(),
            history_target: None,
            event: super::TextHistoryEvent::Edit,
            previous,
            next: Some(previous),
            source: PieceSource::Edit,
            origin_view: Some(origin_view),
        };
        self.preparation = Some(Preparation(Arc::new(Mutex::new(Some(request)))));
        true
    }

    pub(crate) fn queue_history_preparation(
        &mut self,
        target: u64,
        previous: CursorRange,
        origin_view: Option<u64>,
        event: super::TextHistoryEvent,
    ) -> bool {
        if self.is_preparing_text() || self.is_loading_preview {
            return false;
        }
        let request = PrepareTextRequest {
            cell_text: false,
            transform: None,
            copy_metadata: None,
            base: self.document.history_token(),
            document: self.document.clone(),
            format: self.format.clone(),
            replacements: Vec::new(),
            history_target: Some(target),
            event,
            previous,
            next: None,
            source: PieceSource::Edit,
            origin_view,
        };
        self.preparation = Some(Preparation(Arc::new(Mutex::new(Some(request)))));
        true
    }

    pub(crate) fn prepare_loaded_replacement(
        mut self,
        loaded: Self,
        source: Option<PieceSource>,
    ) -> io::Result<Self> {
        let base = self
            .prepared_history_base
            .take()
            .unwrap_or_else(|| self.document.history_token());
        self.document.set_bulk_intake(true);
        let replaced = match source {
            Some(source) => self.replace_from_loaded_buffer_source(loaded, source),
            None => self.replace_from_loaded_buffer(loaded),
        };
        if !replaced {
            return Err(io::Error::other(
                "Could not prepare loaded text; current text was kept",
            ));
        }
        self.document.set_bulk_intake(false);
        self.prepared_history_base = Some(base);
        Ok(self)
    }
    #[must_use]
    pub(crate) fn is_preparing_text(&self) -> bool {
        self.preparation.is_some()
    }
    pub(crate) fn queue_text_preparation(
        &mut self,
        replacements: Vec<(Range<usize>, String)>,
        previous: CursorRange,
        next: Option<CursorRange>,
        source: PieceSource,
        origin_view: Option<u64>,
    ) -> bool {
        if let Some(store) = self.document.piece_tree().store()
            && let Err(cause) =
                store.check_bulk_capacity(replacements.iter().map(|(_, text)| text.len()).sum())
        {
            self.storage_refusal = Some(cause.to_string());
            return false;
        }
        if self.is_loading_preview
            || self.is_preparing_text()
            || replacements.is_empty()
            || self.document.piece_tree().read_fault().is_some()
            || self
                .document
                .validate_char_replacements(&replacements)
                .is_err()
        {
            return false;
        }
        let request = PrepareTextRequest {
            cell_text: false,
            transform: None,
            copy_metadata: None,
            base: self.document.history_token(),
            document: self.document.clone(),
            format: self.format.clone(),
            replacements,
            history_target: None,
            event: super::TextHistoryEvent::Edit,
            previous,
            next,
            source,
            origin_view,
        };
        self.preparation = Some(Preparation(Arc::new(Mutex::new(Some(request)))));
        true
    }
    /// Queues text too large for the UI thread that replaces `range` inside
    /// one grid-table cell: the worker writes it as `markdown::cell_text`
    /// does (line breaks to spaces, pipes escaped) before it is inserted.
    pub(crate) fn queue_cell_text_preparation(
        &mut self,
        range: Range<usize>,
        text: String,
        previous: CursorRange,
        source: PieceSource,
        origin_view: u64,
    ) -> bool {
        let queued = self.queue_text_preparation(
            vec![(range, text)],
            previous,
            None,
            source,
            Some(origin_view),
        );
        if queued && let Some(preparation) = &self.preparation {
            let mut request = preparation
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(request) = request.as_mut() {
                request.cell_text = true;
            }
        }
        queued
    }
    pub(crate) fn take_text_preparation(&mut self) -> Option<PrepareTextRequest> {
        self.preparation
            .as_ref()?
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }
    pub(crate) fn retry_text_preparation(&mut self, request: PrepareTextRequest) {
        if let Some(preparation) = &self.preparation {
            *preparation
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(request);
        }
    }
    pub(crate) fn cancel_text_preparation(&mut self) {
        self.preparation = None;
    }
    pub(crate) fn install_prepared_text(
        &mut self,
        prepared: PreparedText,
    ) -> Result<CursorRange, Box<PreparedText>> {
        self.preparation = None;
        if self.document.history_token() != prepared.base {
            return Err(Box::new(prepared));
        }
        let selection = prepared.selection;
        let event = prepared.event;
        self.document = prepared.document;
        self.reconcile_fence_log();
        self.format = prepared.format;
        self.apply_text_metadata_refresh(
            self.document_revision(),
            prepared.metadata.artifact_summary,
            self.format.clone(),
        );
        self.active_selection = None;
        self.note_text_history_event(event);
        self.decide_dirty_after_change();
        Ok(selection)
    }
}

impl PreparedText {
    pub(crate) fn transformed_range(&self, range: Range<usize>) -> Range<usize> {
        let mut start = range.start;
        let mut end = range.end;
        for (edit, inserted) in &self.changes {
            if start >= edit.end && start != edit.start {
                start = start.saturating_sub(edit.len()).saturating_add(*inserted);
            } else if start > edit.start {
                start = edit.start;
            }
            if end >= edit.end {
                end = end.saturating_sub(edit.len()).saturating_add(*inserted);
            } else if end >= edit.start {
                end = edit.start + inserted;
            }
        }
        start..end
    }

    pub(crate) fn rebase_after_preflight(mut self, base: HistoryToken) -> Self {
        self.base = base;
        self
    }

    pub(crate) fn transformed_selection(
        &self,
        view: u64,
        selection: Option<CursorRange>,
    ) -> CursorRange {
        let mut selection = selection.unwrap_or(self.previous);
        if self.origin_view == Some(view) && selection == self.previous {
            return self.selection;
        }
        for (range, inserted) in &self.changes {
            for cursor in [&mut selection.primary, &mut selection.secondary] {
                if cursor.index >= range.end {
                    cursor.index = cursor
                        .index
                        .saturating_sub(range.len())
                        .saturating_add(*inserted);
                } else if cursor.index >= range.start {
                    cursor.index = range.start + inserted;
                }
            }
        }
        let end = self.document.piece_tree().len_chars();
        selection.primary.index = selection.primary.index.min(end);
        selection.secondary.index = selection.secondary.index.min(end);
        selection
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BufferState, CharCursor, CursorRange, PieceSource, TextDocument,
        normalize_inserted_text_line_endings, try_analyze_piece_tree_text,
    };
    use crate::app::services::session_store::SessionStore;
    #[test]
    fn preparation_inspects_owned_input_without_reading_newly_sealed_bodies() {
        let root = tempfile::tempdir().unwrap();
        let store = SessionStore::new(root.path().into());
        let handle = store.chunk_store_handle().unwrap();
        handle.set_limits(0, 0);
        let mut buffer = BufferState::new("paste".into(), "base".into(), None);
        buffer.document.bind_store(handle.clone()).unwrap();
        let text = crate::profile::fixtures::text(40 * 1024 * 1024, 123);
        let expected_bytes = normalize_inserted_text_line_endings(
            &text,
            buffer.format.preferred_line_ending_style(),
        )
        .len();
        assert!(buffer.queue_text_preparation(
            vec![(0..4, text)],
            CursorRange::default(),
            None,
            PieceSource::Paste,
            None,
        ));
        let before = handle.epoch().read_count();
        let prepared = buffer
            .take_text_preparation()
            .unwrap()
            .prepare_with_store(Some(handle.clone()))
            .unwrap();
        assert!(
            handle.epoch().read_count() - before <= 2,
            "preparation must not read back the pasted store bodies"
        );
        let expected = try_analyze_piece_tree_text(
            prepared.document.piece_tree(),
            &mut prepared.format.clone(),
        )
        .unwrap()
        .metadata;
        assert_eq!(prepared.metadata, expected);
        assert!(buffer.install_prepared_text(prepared).is_ok());
        assert_eq!(buffer.document.piece_tree().len_bytes(), expected_bytes);
        buffer.document.undo_last_operation().unwrap();
        assert_eq!(buffer.text(), "base");
        buffer.document.redo_last_operation().unwrap();
        assert_eq!(buffer.document.piece_tree().len_bytes(), expected_bytes);
    }

    #[test]
    fn prepared_unicode_is_atomic_undoable_bound_and_scan_preserves_the_viewport_cache() {
        let root = tempfile::tempdir().unwrap();
        let store = SessionStore::new(root.path().into());
        let handle = store.chunk_store_handle().unwrap();
        let mut buffer = BufferState::new("paste".into(), "base".into(), None);
        buffer.document.bind_store(handle.clone()).unwrap();
        let snapshot = buffer.document.snapshot();
        let text = "λ🦀\n".repeat(400_000);
        let previous = CursorRange::one(CharCursor::new(0));
        assert!(buffer.queue_text_preparation(
            vec![(0..0, text.clone())],
            previous,
            None,
            PieceSource::Paste,
            None
        ));
        assert_eq!(buffer.text(), "base");
        assert!(buffer.is_preparing_text());
        let prepared = buffer
            .take_text_preparation()
            .unwrap()
            .prepare_with_store(Some(handle.clone()))
            .unwrap();
        let selection = prepared.selection;
        assert!(buffer.install_prepared_text(prepared).is_ok());
        let expected = normalize_inserted_text_line_endings(
            &text,
            buffer.format.preferred_line_ending_style(),
        )
        .into_owned();
        assert_eq!(selection.primary.index, expected.chars().count());
        assert!(!buffer.is_preparing_text());
        assert_eq!(buffer.text(), format!("{expected}base"));
        assert_eq!(snapshot.extract_text(), "base");
        store.flush_text_chunks().unwrap();
        handle.set_limits(0, 0);
        handle.set_limits(4 * 1024 * 1024, 1024 * 1024);
        let _pin = buffer.document.piece_tree().pin_range(0..1).unwrap();
        let cached = handle.cached_bytes();
        assert!(cached > 0);
        buffer.document.try_content_digest().unwrap();
        assert_eq!(
            handle.cached_bytes(),
            cached,
            "scan must not populate or evict viewport bodies"
        );
        let mut restored = buffer.document.clone();
        restored.undo_last_operation().unwrap();
        assert_eq!(restored.extract_text(), "base");
        restored.redo_last_operation().unwrap();
        assert_eq!(restored.extract_text(), format!("{expected}base"));
    }
    #[test]
    fn unbound_sealed_text_and_divergent_clones_remain_readable() {
        let mut document = TextDocument::new(String::new());
        let text = "λ".repeat(300_000);
        document.insert_direct(0, &text);
        let original = document.snapshot();
        let mut clone = document.clone();
        document.insert_direct(0, "first");
        clone.insert_direct(0, "second");
        assert_eq!(original.extract_text(), text);
        assert_eq!(document.extract_text(), format!("first{text}"));
        assert_eq!(clone.extract_text(), format!("second{text}"));
    }
}

#[cfg(test)]
mod history_preparation_tests {
    use super::{BufferState, CursorRange, PieceSource};
    use crate::app::services::session_store::SessionStore;
    #[test]
    fn prepared_history_is_atomic_and_reuses_existing_text_without_new_body_writes() {
        let root = tempfile::tempdir().unwrap();
        let session = SessionStore::new(root.path().to_owned());
        let store = session.chunk_store_handle().unwrap();
        let mut buffer = BufferState::new("history".into(), "base".into(), None);
        buffer.document_mut().bind_store(store.clone()).unwrap();
        let initial = buffer.document().history_now();
        let text = format!("λ{}", buffer.document().preferred_line_ending_str()).repeat(200_000);
        buffer.queue_text_preparation(
            vec![(0..0, text.clone())],
            CursorRange::default(),
            None,
            PieceSource::Paste,
            None,
        );
        let prepared = buffer
            .take_text_preparation()
            .unwrap()
            .prepare_with_store(Some(store.clone()))
            .unwrap();
        assert!(buffer.install_prepared_text(prepared).is_ok());
        let pasted = buffer.document().history_now();
        session.flush_text_chunks().unwrap();
        let hashed = store.hashed_bytes();
        assert!(buffer.document().history_needs_preparation(initial));
        buffer.queue_history_preparation(
            initial,
            CursorRange::default(),
            None,
            super::super::TextHistoryEvent::Replay,
        );
        assert_eq!(
            buffer.document().piece_tree().len_chars(),
            text.chars().count() + 4
        );
        let prepared = buffer
            .take_text_preparation()
            .unwrap()
            .prepare_with_store(Some(store.clone()))
            .unwrap();
        assert!(buffer.install_prepared_text(prepared).is_ok());
        assert_eq!(buffer.text(), "base");
        buffer.queue_history_preparation(
            pasted,
            CursorRange::default(),
            None,
            super::super::TextHistoryEvent::Navigate,
        );
        let prepared = buffer
            .take_text_preparation()
            .unwrap()
            .prepare_with_store(Some(store.clone()))
            .unwrap();
        assert!(buffer.install_prepared_text(prepared).is_ok());
        assert_eq!(buffer.text(), format!("{text}base"));
        session.flush_text_chunks().unwrap();
        assert_eq!(store.hashed_bytes(), hashed);
    }
}
