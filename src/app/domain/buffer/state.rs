use super::analysis::{
    IncrementalMetadataEdit, IncrementalMetadataUpdate, buffer_text_metadata_from_edit,
};
use super::{
    BufferLength, BufferTextMetadata, DocumentSnapshot, EncodingSource, LineEndingStyle,
    TextArtifactSummary, TextDocument, TextDocumentOperationRecord, TextFormatMetadata,
    TextHistoryApplyError, TextReplacementError, TextReplacements,
    buffer_text_metadata_from_piece_tree, name_changes,
};
use crate::app::CanonicalPathKey;
use crate::app::domain::CursorRange;
use crate::app::domain::markdown::SavedTables;
use std::io;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

mod markdown;
mod metadata;
mod preparation;
mod saved_text;
pub(crate) use preparation::{BULK_TEXT_BYTES, PrepareTextRequest, PreparedText};
pub(crate) use saved_text::SavedText;
#[cfg(test)]
mod tests;

#[cfg(test)]
thread_local! {
    static TAB_CHARACTER_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Texts looked through for a tab character on this thread since the last call.
#[cfg(test)]
pub(crate) fn take_tab_character_scans() -> usize {
    TAB_CHARACTER_SCANS.with(|scans| scans.replace(0))
}

static NEXT_BUFFER_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_TEMP_BUFFER_ID: AtomicU64 = AtomicU64::new(1);

pub type BufferId = u64;
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StorageAttention {
    Unsaved,
    Unreadable(String),
}
impl BufferState {
    pub(crate) fn storage_revision(&self) -> super::SnapshotRevision {
        self.document.snapshot_revision()
    }
    pub(crate) fn acknowledge_storage(&mut self, revision: &super::SnapshotRevision) {
        self.storage_committed_revision = Some(revision.clone());
        if self.storage_revision() == *revision
            && matches!(self.storage_attention, Some(StorageAttention::Unsaved))
        {
            self.storage_attention = None;
        }
    }
    pub(crate) fn update_storage_attention(&mut self, failing: bool) {
        if let Some(cause) = self.document.piece_tree().read_fault() {
            self.storage_attention = Some(StorageAttention::Unreadable(cause));
            return;
        }
        let changed = self.storage_committed_revision.as_ref() != Some(&self.storage_revision());
        let edited = self
            .document
            .history_entries()
            .iter()
            .any(|e| e.source != super::PieceSource::Load)
            || self.document.history_now() != self.document.history_tip()
            || (self.path.is_none() && self.document.piece_tree().len_bytes() > 0);
        self.storage_attention =
            (failing && changed && edited).then_some(StorageAttention::Unsaved);
    }
}

#[derive(Clone)]
pub struct BufferState {
    pub(crate) id: BufferId,
    document: TextDocument,
    pub name: String,
    pub(crate) storage_attention: Option<StorageAttention>,
    pub(crate) storage_committed_revision: Option<super::SnapshotRevision>,
    pub(crate) storage_refusal: Option<Box<str>>,
    pub(crate) path: Option<PathBuf>,
    pub(crate) path_key: Option<CanonicalPathKey>,
    pub is_dirty: bool,
    pub(crate) is_settings_file: bool,
    /// True while this buffer contains only the bounded first-visible prefix of
    /// a large file and full hydration is still running.
    pub(crate) is_loading_preview: bool,
    /// True in the shell of a restored tab whose text is still only in the
    /// session store: anything typed there would go with the shell.
    pub(crate) is_unloaded: bool,
    /// True in such a shell while its text is being loaded to be shown: what
    /// is typed is kept for the text, and the editor says that it comes.
    pub(crate) text_is_coming: bool,
    pub(crate) pending_source_check: bool,
    pub(crate) show_control_chars: bool,
    /// Markdown display (heading colour) for this document. Off by default
    /// for every file; switched per tab and kept in the session.
    pub(crate) markdown: bool,
    /// How the document's tables are shown, as of the last time the session
    /// was captured or Markdown was switched off; kept in the session.
    pub(crate) tables: Option<SavedTables>,
    pub(crate) right_to_left_reading_order: bool,
    /// Whether the name is the first line of the text (see `title`).
    pub(super) named_by_text: bool,
    pub temp_id: String,
    pub(crate) artifact_summary: TextArtifactSummary,
    pub(crate) format: TextFormatMetadata,
    pub(crate) disk_state: Option<DiskFileState>,
    saved_text: Option<Box<SavedText>>,
    /// Last disk version actually read; differs from the saved baseline during a conflict.
    pub(crate) observed_disk_digest: Option<String>,
    pub(crate) observed_disk_missing: bool,
    pub(crate) pending_disk_observation: bool,
    pub(crate) pending_reopen_external: Option<u64>,
    pub(crate) pending_reopen_original: Option<Box<TextDocument>>,
    pub(crate) replacement_ready: bool,
    pub(crate) prepared_history_base: Option<super::HistoryToken>,
    pub freshness: BufferFreshness,
    pub(crate) active_selection: Option<Range<usize>>,
    pub(crate) has_non_compliant_characters: bool,
    refresh: BufferRefreshState,
    preparation: Option<preparation::Preparation>,
}

#[derive(Clone)]
struct BufferRefreshState {
    text_metadata_refresh_stale: bool,
    line_ending_metadata_exact: bool,
    encoding_compliance_stale: bool,
    pending_text_history_event: Option<(super::HistoryToken, TextHistoryEvent)>,
    /// The document state the metadata last accounted for an operation in.
    metadata_applied_for: Option<super::HistoryToken>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextHistoryEvent {
    Edit,
    Replay,
    Navigate,
}

struct BufferBuildState {
    name: String,
    path: Option<PathBuf>,
    path_key: Option<CanonicalPathKey>,
    is_dirty: bool,
    temp_id: String,
    format: TextFormatMetadata,
    disk_state: Option<DiskFileState>,
    freshness: BufferFreshness,
    show_control_chars: bool,
    markdown: bool,
    right_to_left_reading_order: bool,
    text_metadata_refresh_stale: bool,
}

pub struct RestoredBufferState {
    pub(crate) id: BufferId,
    pub(crate) name: String,
    pub(crate) content: String,
    pub(crate) path: Option<PathBuf>,
    pub(crate) is_dirty: bool,
    pub(crate) temp_id: String,
    pub(crate) format: TextFormatMetadata,
    pub(crate) disk_state: Option<DiskFileState>,
    pub(crate) freshness: BufferFreshness,
    pub(crate) show_control_chars: bool,
    pub(crate) markdown: bool,
    pub(crate) right_to_left_reading_order: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BufferViewStatus {
    pub(crate) cursor_line: Option<usize>,
    pub(crate) cursor_column: Option<usize>,
    pub(crate) selection_chars: usize,
}

impl BufferState {
    #[must_use]
    pub fn new(name: String, content: String, path: Option<PathBuf>) -> Self {
        let (format, text_metadata) = super::detected_text_format_and_metadata(
            &content,
            "UTF-8".to_owned(),
            false,
            EncodingSource::DefaultForNewFile,
            false,
        );
        Self::with_format_and_metadata(name, content, path, format, text_metadata)
    }

    #[must_use]
    pub(crate) fn with_encoding(
        name: String,
        content: String,
        path: Option<PathBuf>,
        encoding: String,
        has_bom: bool,
    ) -> Self {
        let (format, text_metadata) = super::detected_text_format_and_metadata(
            &content,
            encoding,
            has_bom,
            EncodingSource::Heuristic,
            false,
        );
        Self::with_format_and_metadata(name, content, path, format, text_metadata)
    }

    fn with_format_and_metadata(
        name: String,
        content: String,
        path: Option<PathBuf>,
        format: TextFormatMetadata,
        text_metadata: BufferTextMetadata,
    ) -> Self {
        let document =
            TextDocument::with_preferred_line_ending(content, text_metadata.preferred_line_ending);
        Self::with_document_text_metadata_refresh_state(
            name,
            document,
            path,
            format,
            text_metadata,
            false,
        )
    }

    pub(crate) fn with_document_text_metadata_refresh_state(
        name: String,
        document: TextDocument,
        path: Option<PathBuf>,
        format: TextFormatMetadata,
        text_metadata: BufferTextMetadata,
        text_metadata_refresh_stale: bool,
    ) -> Self {
        Self::build(
            next_buffer_id(),
            document,
            text_metadata,
            BufferBuildState {
                path_key: path.as_deref().map(CanonicalPathKey::from_path),
                name,
                path,
                is_dirty: false,
                temp_id: next_temp_id(),
                format,
                disk_state: None,
                freshness: BufferFreshness::InSync,
                show_control_chars: false,
                markdown: false,
                right_to_left_reading_order: false,
                text_metadata_refresh_stale,
            },
        )
    }

    pub(crate) fn restored_with_text_metadata(
        restored: RestoredBufferState,
        text_metadata: BufferTextMetadata,
    ) -> Self {
        let document = TextDocument::with_preferred_line_ending(
            restored.content.clone(),
            text_metadata.preferred_line_ending,
        );
        Self::restored_with_document_text_metadata(restored, document, text_metadata)
    }

    pub(crate) fn restored_with_document_text_metadata(
        restored: RestoredBufferState,
        document: TextDocument,
        text_metadata: BufferTextMetadata,
    ) -> Self {
        register_existing_buffer_id(restored.id);
        Self::restore_build(restored, document, text_metadata)
    }

    fn restore_build(
        restored: RestoredBufferState,
        document: TextDocument,
        text_metadata: BufferTextMetadata,
    ) -> Self {
        Self::build(
            restored.id,
            document,
            text_metadata,
            BufferBuildState {
                path_key: restored.path.as_deref().map(CanonicalPathKey::from_path),
                name: restored.name,
                path: restored.path,
                is_dirty: restored.is_dirty,
                temp_id: restored.temp_id,
                format: restored.format,
                disk_state: restored.disk_state,
                freshness: restored.freshness,
                show_control_chars: restored.show_control_chars,
                markdown: restored.markdown,
                right_to_left_reading_order: restored.right_to_left_reading_order,
                text_metadata_refresh_stale: false,
            },
        )
    }

    #[must_use]
    pub fn document(&self) -> &TextDocument {
        &self.document
    }

    pub fn document_mut(&mut self) -> &mut TextDocument {
        &mut self.document
    }

    #[must_use]
    pub fn text(&self) -> String {
        self.document.extract_text()
    }

    /// The line, the column and the start of the line of a match.
    pub(crate) fn preview_for_match(
        &self,
        range: &Range<usize>,
    ) -> std::io::Result<(usize, usize, String)> {
        super::piece_tree::preview::preview_for_match(self.document.piece_tree(), range)
    }

    #[must_use]
    pub fn document_snapshot(&self) -> DocumentSnapshot {
        self.document.snapshot()
    }

    #[must_use]
    pub(crate) fn document_revision(&self) -> u64 {
        self.document.piece_tree().generation()
    }

    pub(crate) fn current_file_length(&self) -> BufferLength {
        BufferLength::from_metrics(self.document.piece_tree().metrics(), self.line_count())
    }

    /// Whether showing control characters would change the text on screen.
    /// Looks for a tab in all of it when nothing else answers.
    pub(crate) fn has_visible_control_substitutions(&self) -> io::Result<bool> {
        if self.has_control_substitutions_besides_tabs() {
            return Ok(true);
        }
        self.contains_tab_character()
    }

    /// A line break or a control character the text is known to have.
    pub(crate) fn has_control_substitutions_besides_tabs(&self) -> bool {
        self.line_count() > 1 || self.artifact_summary.has_control_chars()
    }

    /// Looks through the text up to its first tab character. Text that is not
    /// in memory is read without keeping it there. `Err` also for a short text
    /// that the disk does not deliver in time.
    pub(crate) fn contains_tab_character(&self) -> io::Result<bool> {
        #[cfg(test)]
        TAB_CHARACTER_SCANS.with(|scans| scans.set(scans.get() + 1));
        let tree = self.document.piece_tree();
        // A longer text would not fit in memory for this look.
        let short = tree.len_bytes() <= 1024 * 1024;
        if short && !tree.range_ready(0..tree.len_chars(), &mut super::TextPin::default()) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        for span in tree.try_spans_for_range(0..tree.len_chars()) {
            if span?.text.contains('\t') {
                return Ok(true);
            }
        }
        Ok(false)
    }

    #[must_use]
    pub(crate) fn view_status(&self, cursor_range: Option<CursorRange>) -> BufferViewStatus {
        let tree = self.document.piece_tree();
        // `None` also while the text around the caret is not there yet.
        let position = cursor_range.and_then(|range| tree.shown_position(range.primary.index));
        let cursor_line = position.map(|position| position.line_index + 1);
        let cursor_column = position.map(|position| position.column_index + 1);
        let selection_chars = cursor_range.map_or(0, |range| {
            range.primary.index.abs_diff(range.secondary.index)
        });

        BufferViewStatus {
            cursor_line,
            cursor_column,
            selection_chars,
        }
    }

    #[cfg(test)]
    pub(crate) fn replace_text(&mut self, text: String) {
        self.document.replace_text(text);
        self.refresh_text_metadata();
    }

    pub(crate) fn mark_as_loading_preview(&mut self) {
        self.is_loading_preview = true;
    }

    pub(crate) fn replace_from_loaded_buffer(&mut self, loaded: BufferState) -> bool {
        let source = if self
            .saved_digest()
            .zip(loaded.saved_digest())
            .is_some_and(|(saved, digest)| saved != digest)
        {
            super::PieceSource::External
        } else {
            super::PieceSource::Load
        };
        self.replace_from_loaded_buffer_source(loaded, source)
    }

    pub(crate) fn replace_from_loaded_buffer_source(
        &mut self,
        mut loaded: BufferState,
        source: super::PieceSource,
    ) -> bool {
        if self.is_preparing_text() {
            return false;
        }
        let id = self.id;
        let temp_id = self.temp_id.clone();
        // A display choice of the tab, not of the loaded text: reloading or
        // finishing a preview keeps it.
        let markdown = self.markdown;
        if let Some(base) = loaded.prepared_history_base.take() {
            if base != self.document.history_token() {
                return false;
            }
            let tables = self.tables.take();
            *self = loaded;
            name_changes::raise();
            self.id = id;
            self.temp_id = temp_id;
            self.markdown = markdown;
            self.tables = tables;
            self.reconcile_fence_log();
            self.active_selection = None;
            self.refresh.pending_text_history_event = None;
            return true;
        }
        let history = if self.is_loading_preview {
            None
        } else {
            if self
                .document
                .replace_document_references(&loaded.document, source)
                .is_err()
            {
                return false;
            }
            loaded.replacement_ready = false;
            Some(self.document.clone())
        };
        let tables = self.tables.take();
        *self = loaded;
        name_changes::raise();
        self.id = id;
        self.temp_id = temp_id;
        self.markdown = markdown;
        self.tables = tables;
        if let Some(document) = history {
            self.document = document;
        }
        self.reconcile_fence_log();
        self.active_selection = None;
        self.refresh.pending_text_history_event = None;
        true
    }

    /// Preserve recovered text/undo without retaining an obsolete disk baseline.
    pub(crate) fn recover_as_untitled(&mut self, label: &str) {
        self.set_path(None);
        self.disk_state = None;
        self.set_saved_text(None);
        self.freshness = BufferFreshness::InSync;
        self.is_settings_file = false;
        self.is_dirty = true;
        self.set_name(format!("{} ({label})", self.name));
    }

    /// Gives the buffer another name, which no longer follows the text.
    /// Assigning the field is for a buffer no tab shows yet: see
    /// `name_changes`.
    pub(crate) fn set_name(&mut self, name: String) {
        self.named_by_text = false;
        if self.name != name {
            self.name = name;
            name_changes::raise();
        }
    }

    pub(crate) fn set_path(&mut self, path: Option<PathBuf>) {
        self.path_key = path.as_deref().map(CanonicalPathKey::from_path);
        self.path = path;
    }

    pub(crate) fn replace_format_without_text_change(&mut self, format: TextFormatMetadata) {
        self.format = format;
        self.sync_document_preferred_line_ending();
        self.encoding_compliance_unknown();
    }

    pub(crate) fn replace_char_ranges_with_undo(
        &mut self,
        replacements: TextReplacements<'_>,
        previous_selection: CursorRange,
        next_selection: CursorRange,
    ) -> Result<(), TextReplacementError> {
        if self.awaits_text() {
            return Err(TextReplacementError::InvalidRange);
        }
        self.document.replace_char_ranges_with_undo(
            replacements,
            previous_selection,
            next_selection,
        )?;
        self.note_text_history_event(TextHistoryEvent::Edit);
        let latest_edit = self.document.latest_operation_record().cloned();
        self.refresh_text_metadata_after_operation(latest_edit.as_ref());
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn push_text_edit_operation_with_source(
        &mut self,
        record: crate::app::domain::buffer::OperationRecord,
        source: super::PieceSource,
    ) {
        self.document
            .push_edit_operation_with_source(record, source);
        self.note_text_history_event(TextHistoryEvent::Edit);
    }

    /// Latest input wins, including undo boundaries and IME before text commits.
    pub(crate) fn note_text_history_event(&mut self, event: TextHistoryEvent) {
        self.refresh.pending_text_history_event = Some((self.document.history_token(), event));
    }

    pub(crate) fn take_text_history_event(&mut self) -> Option<TextHistoryEvent> {
        self.refresh
            .pending_text_history_event
            .take()
            .filter(|(token, _)| *token == self.document.history_token())
            .map(|(_, event)| event)
    }

    pub(crate) fn validate_char_replacements(
        &self,
        replacements: TextReplacements<'_>,
    ) -> Result<(), TextReplacementError> {
        self.document.validate_char_replacements(replacements)
    }

    pub(crate) fn undo_last_text_operation(&mut self) -> Option<CursorRange> {
        self.replay_text_operation(true)
    }

    pub(crate) fn redo_last_text_operation(&mut self) -> Option<CursorRange> {
        self.replay_text_operation(false)
    }

    /// Undoes or redoes one operation unless text preparation owns the document.
    fn replay_text_operation(&mut self, undo: bool) -> Option<CursorRange> {
        if self.is_preparing_text() {
            return None;
        }
        let selection = if undo {
            self.document.undo_last_operation()
        } else {
            self.document.redo_last_operation()
        }?;
        self.note_text_history_event(TextHistoryEvent::Replay);
        // The record is the operation as first made: an undo applied it backwards.
        let applied = self
            .document
            .latest_operation_record()
            .map(|record| metadata::as_applied(record, undo));
        self.refresh_text_metadata_after_operation(applied.as_ref());
        Some(selection)
    }

    pub(crate) fn navigate_history(
        &mut self,
        target: u64,
    ) -> Result<CursorRange, TextHistoryApplyError> {
        if self.is_preparing_text() {
            return Err(TextHistoryApplyError::Conflict);
        }
        let selection = self.document.navigate_history(target)?;
        self.note_text_history_event(TextHistoryEvent::Navigate);
        self.refresh_text_metadata();
        self.mark_dirty_after_local_edit();
        Ok(selection)
    }

    #[must_use]
    pub(crate) fn display_name(&self) -> String {
        self.name.clone()
    }

    /// The buffer's path as shown to the user, or its name when it has none.
    #[must_use]
    pub(crate) fn path_or_name(&self) -> String {
        self.path
            .as_ref()
            .map_or_else(|| self.name.clone(), |path| path.display().to_string())
    }

    #[must_use]
    pub(crate) fn overflow_context_label(&self) -> Option<String> {
        self.path.as_ref().map(|path| path.display().to_string())
    }

    fn build(
        id: BufferId,
        document: TextDocument,
        text_metadata: BufferTextMetadata,
        state: BufferBuildState,
    ) -> Self {
        Self {
            id,
            document: markdown::reconciled(document, state.markdown),
            named_by_text: state.name == super::title::UNTITLED,
            name: state.name,
            storage_attention: None,
            storage_committed_revision: None,
            storage_refusal: None,
            path: state.path,
            path_key: state.path_key,
            is_dirty: state.is_dirty,
            is_settings_file: false,
            is_loading_preview: false,
            is_unloaded: false,
            text_is_coming: false,
            pending_source_check: false,
            show_control_chars: state.show_control_chars,
            markdown: state.markdown,
            tables: None,
            right_to_left_reading_order: state.right_to_left_reading_order,
            temp_id: state.temp_id,
            artifact_summary: text_metadata.artifact_summary,
            format: state.format,
            disk_state: state.disk_state,
            saved_text: None,
            observed_disk_digest: None,
            observed_disk_missing: false,
            pending_disk_observation: false,
            pending_reopen_external: None,
            pending_reopen_original: None,
            replacement_ready: false,
            prepared_history_base: None,
            freshness: state.freshness,
            active_selection: None,
            has_non_compliant_characters: text_metadata.has_non_compliant_characters,
            preparation: None,
            refresh: BufferRefreshState {
                text_metadata_refresh_stale: state.text_metadata_refresh_stale,
                line_ending_metadata_exact: !state.text_metadata_refresh_stale,
                encoding_compliance_stale: false,
                pending_text_history_event: None,
                metadata_applied_for: None,
            },
        }
    }
}

fn next_buffer_id() -> BufferId {
    NEXT_BUFFER_ID.fetch_add(1, Ordering::Relaxed)
}

pub(crate) fn register_existing_buffer_id(id: BufferId) {
    NEXT_BUFFER_ID.fetch_max(id.saturating_add(1), Ordering::Relaxed);
}

fn next_temp_id() -> String {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or_default(|duration| duration.as_nanos());
    let sequence = NEXT_TEMP_BUFFER_ID.fetch_add(1, Ordering::Relaxed);
    format!("buffer-{timestamp}-{sequence}")
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiskFileState {
    pub modified_millis: Option<u64>,
    pub len: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BufferFreshness {
    #[default]
    InSync,
    AutoReloaded,
    StaleOnDisk,
    ConflictOnDisk,
    MissingOnDisk,
}

/// Whether the document differs from its file: the text last synchronised with
/// disk, and the comparison an undo, a redo or a history jump asks for.
impl BufferState {
    /// Digest of the text the document was last synchronised with on disk.
    pub(crate) fn saved_digest(&self) -> Option<&str> {
        self.saved_text.as_deref().map(SavedText::digest)
    }

    /// Whether the document is only a stand-in until its text is loaded, so
    /// that it cannot be edited.
    pub(crate) fn awaits_text(&self) -> bool {
        self.is_loading_preview || self.is_unloaded
    }

    /// Gives the document an id that no other has, and returns it.
    pub(crate) fn take_new_id(&mut self) -> BufferId {
        self.id = next_buffer_id();
        self.id
    }

    /// Whether the document has a path where no file has been yet.
    pub(crate) fn awaits_first_save(&self) -> bool {
        self.path.is_some()
            && self.observed_disk_missing
            && self.observed_disk_digest.is_none()
            && self.saved_text.is_none()
    }

    /// Every change of the saved text goes through here.
    pub(crate) fn set_saved_text(&mut self, saved: Option<SavedText>) {
        self.saved_text = saved.map(Box::new);
    }

    /// `saved` is what the file holds now, as last written or read.
    pub(crate) fn synchronise_with(&mut self, saved: Option<SavedText>) {
        self.observed_disk_digest = saved.as_ref().map(|saved| saved.digest.clone());
        self.observed_disk_missing = false;
        self.set_saved_text(saved);
    }

    /// The digest kept with a restored document. Without unsaved edits its
    /// text is the saved one, so the length is known as well.
    pub(crate) fn restore_saved_digest(&mut self, digest: Option<String>) {
        let bytes = (!self.is_dirty).then(|| self.document.piece_tree().len_bytes());
        self.set_saved_text(digest.map(|digest| SavedText::new(digest, bytes)));
    }

    pub fn sync_to_disk_state(&mut self, disk_state: Option<DiskFileState>) {
        self.document.seal_history_group();
        if !self.is_dirty {
            let saved = disk_state
                .is_some()
                .then(|| SavedText::of(&self.document.snapshot()))
                .transpose();
            let Ok(saved) = saved else {
                return;
            };
            self.synchronise_with(saved);
        }
        self.set_disk_state(disk_state, BufferFreshness::InSync);
    }

    /// A save has written `saved`, the text the document had at `revision`.
    /// The document may have been edited since, or undone or redone, which
    /// held it against the text saved before.
    pub(crate) fn finish_save(
        &mut self,
        saved: Option<SavedText>,
        revision: super::DocumentRevision,
    ) {
        self.synchronise_with(saved);
        if self.document.revision_key() == revision {
            self.is_dirty = false;
        } else {
            self.compare_with_saved_text();
        }
    }

    pub(crate) fn mark_dirty_after_local_edit(&mut self) {
        self.decide_dirty_after_change();
        if self.freshness == BufferFreshness::AutoReloaded {
            self.freshness = BufferFreshness::InSync;
        }
    }

    /// An edit makes the document differ from its file. A step in the history
    /// can bring the saved text back.
    fn decide_dirty_after_change(&mut self) {
        let navigating = self
            .refresh
            .pending_text_history_event
            .as_ref()
            .is_some_and(|(token, event)| {
                *token == self.document.history_token()
                    && matches!(event, TextHistoryEvent::Replay | TextHistoryEvent::Navigate)
            });
        if navigating {
            self.compare_with_saved_text();
            return;
        }
        self.is_dirty = true;
        if let Some(saved) = &mut self.saved_text {
            saved.comparison_due = false;
        }
    }

    /// Settles whether the document differs from the saved text. A text of the
    /// same length that is too long to read here is left to the comparison
    /// that [`Self::saved_text_to_compare`] asks for.
    fn compare_with_saved_text(&mut self) {
        let bytes = self.document.piece_tree().len_bytes();
        let Some(saved) = self.saved_text.as_deref_mut() else {
            self.is_dirty = self.path.is_some() || bytes != 0;
            return;
        };
        let possible = saved.bytes.is_none_or(|saved| saved == bytes);
        saved.comparison_due = possible && bytes >= BULK_TEXT_BYTES;
        self.is_dirty = true;
        if possible && !saved.comparison_due {
            let same = self.document.try_content_digest();
            let same = same.is_ok_and(|digest| digest == saved.digest);
            self.finish_saved_text_comparison(same);
        }
    }

    /// The digest the document's text has to be compared with in the
    /// background, if that is still to be done.
    pub(crate) fn saved_text_to_compare(&self) -> Option<&str> {
        let saved = self.saved_text.as_deref()?;
        saved.comparison_due.then_some(saved.digest())
    }

    /// The answer of a comparison of the text the document has now with the
    /// saved text it has now.
    pub(crate) fn finish_saved_text_comparison(&mut self, same: bool) {
        let Some(saved) = &mut self.saved_text else {
            return;
        };
        saved.comparison_due = false;
        self.is_dirty = !same;
        if same {
            saved.bytes = Some(self.document.piece_tree().len_bytes());
        }
    }
}

impl BufferState {
    pub(crate) fn mark_stale_on_disk(&mut self, disk_state: Option<DiskFileState>) {
        self.set_disk_state(disk_state, BufferFreshness::StaleOnDisk);
    }

    pub(crate) fn mark_conflict_on_disk(&mut self, disk_state: Option<DiskFileState>) {
        self.set_disk_state(disk_state, BufferFreshness::ConflictOnDisk);
    }

    pub(crate) fn mark_missing_on_disk(&mut self) {
        self.freshness = BufferFreshness::MissingOnDisk;
    }

    #[must_use]
    pub(crate) fn disk_status_message(&self) -> Option<String> {
        let state = match self.freshness {
            BufferFreshness::InSync => return None,
            BufferFreshness::AutoReloaded => "was reloaded after it changed on disk.",
            BufferFreshness::StaleOnDisk => "changed on disk.",
            BufferFreshness::ConflictOnDisk => "changed on disk. Your tab has unsaved edits.",
            BufferFreshness::MissingOnDisk => "is missing on disk.",
        };
        Some(format!("{} {state}", self.path_or_name()))
    }

    fn set_disk_state(&mut self, disk_state: Option<DiskFileState>, freshness: BufferFreshness) {
        self.disk_state = disk_state;
        self.freshness = freshness;
    }
}

impl BufferState {
    /// Logical lines as the editor counts them (slice, gutter, scroll
    /// extent): one more than the line breaks, a line break being a line
    /// feed (alone or after a CR) or a lone carriage return. Derived from
    /// the text's newline metric and the lone-CR count of its line-ending
    /// metadata, both O(1), so no edit, undo or redo path can make it drift.
    #[must_use]
    pub fn line_count(&self) -> usize {
        self.document.piece_tree().metrics().newlines + 1 + self.format.line_ending_counts.cr
    }

    pub fn refresh_text_metadata(&mut self) {
        let Ok(metadata) =
            buffer_text_metadata_from_piece_tree(self.document.piece_tree(), &mut self.format)
        else {
            return;
        };
        self.apply_text_metadata(metadata);
    }

    /// Updates the metadata for `operation`, the record of the mutation that
    /// brought the document to its current state, oriented the way it was
    /// applied. Each state is accounted for once: a second call for the same
    /// state (a caller and its finalisation both refreshing) does nothing.
    pub(crate) fn refresh_text_metadata_after_operation(
        &mut self,
        operation: Option<&TextDocumentOperationRecord>,
    ) {
        let token = self.document.history_token();
        if self.refresh.metadata_applied_for == Some(token) {
            return;
        }
        self.refresh.metadata_applied_for = Some(token);
        let was_text_metadata_stale = self.refresh.text_metadata_refresh_stale;
        if was_text_metadata_stale && !self.refresh.line_ending_metadata_exact {
            return;
        }

        if operation.is_some_and(|operation| self.can_skip_metadata_rescan(operation)) {
            return;
        }

        if let Some(update) = operation
            .and_then(|operation| self.incremental_text_metadata_after_operation(operation))
        {
            self.apply_text_metadata_fields(update.artifact_summary, update.preferred_line_ending);
            if was_text_metadata_stale || update.needs_background_rescan {
                self.refresh.text_metadata_refresh_stale = true;
            }
            return;
        }

        self.refresh.text_metadata_refresh_stale = true;
        self.refresh.line_ending_metadata_exact = false;
    }

    #[must_use]
    pub(crate) fn encoding_compliance_refresh_needed(&self) -> bool {
        self.refresh.encoding_compliance_stale
    }

    #[must_use]
    pub(crate) fn text_metadata_refresh_needed(&self) -> bool {
        self.refresh.text_metadata_refresh_stale
    }

    /// Applies the check of the text at `revision`. `None` is a check that
    /// could not read it: the last answer stays, and the next change of the
    /// text or its encoding asks again. Asking again at once would read the
    /// unreadable text every frame.
    pub(crate) fn apply_encoding_compliance_refresh(
        &mut self,
        revision: u64,
        has_non_compliant: Option<bool>,
    ) {
        if self.document_revision() != revision {
            return;
        }
        if let Some(has_non_compliant) = has_non_compliant {
            self.has_non_compliant_characters = has_non_compliant;
        }
        self.refresh.encoding_compliance_stale = false;
    }

    pub(crate) fn apply_text_metadata_refresh(
        &mut self,
        revision: u64,
        artifact_summary: TextArtifactSummary,
        format: TextFormatMetadata,
    ) {
        if self.document_revision() != revision {
            return;
        }

        let preferred_line_ending = format.preferred_line_ending_style();
        self.format = format;
        self.apply_text_metadata_fields(artifact_summary, preferred_line_ending);
    }
}
