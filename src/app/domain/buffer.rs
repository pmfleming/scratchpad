mod analysis;
mod document;
pub(crate) mod edit_tree;
mod history;
pub(crate) mod line_diff;
pub(crate) mod name_changes;
mod persistent_vector;
mod piece_tree;
pub use persistent_vector::PersistentVector;
pub(crate) use piece_tree::{PieceBuffer, StorageBlock, StorageCapture, text_cache};
mod snapshot;
mod state;
pub(crate) mod title;
pub(crate) use state::{
    BULK_TEXT_BYTES, PrepareTextRequest, PreparedText, SavedText, StorageAttention,
    TextHistoryEvent, register_existing_buffer_id,
};

pub(crate) use analysis::{
    BufferTextMetadata, StreamedTextInspection, StreamingTextInspector, buffer_text_metadata,
    buffer_text_metadata_from_piece_tree, detected_text_format_and_metadata,
    display_line_count_from_piece_tree, metadata_after_replacements,
    normalize_inserted_text_line_endings, try_analyze_piece_tree_text,
};
pub use analysis::{
    EncodingSource, LineEndingCounts, LineEndingStyle, TextArtifactSummary, TextFormatMetadata,
    platform_default_line_ending,
};
pub use document::TextDocument;
#[cfg(test)]
pub(crate) use document::fault_injection;
pub(crate) use document::{
    DocumentRevision, FenceEditsTaken, FenceLogWatch, HistorySnapshot, HistoryToken, LineRun,
    TextReplacementError, TextReplacements,
};
pub(crate) use history::{
    ByteSpan, HistoryPreview, PieceHistoryEdit, PieceHistoryEdits, PieceHistoryEntry,
    PieceHistoryFlags, TEXT_HISTORY_COALESCE_WINDOW, TextDocumentOperationRecord,
    TextHistoryApplyError, fingerprint_parts, next_text_history_global_seq,
    register_text_history_global_seq, short_digest,
};
pub use history::{
    OperationRecord, PersistedHistoryEdit, PersistedHistoryEntry, PieceSource,
    TextDocumentEditOperation, TextHistoryBudget,
};
pub use piece_tree::{
    AnchorBias, AnchorId, AnchorOwner, AnchorOwnerKind, PieceTreeLineInfo, PieceTreeLite,
    PieceTreeMetrics, PieceTreeSlice, PieceTreeText, TextPin,
};
pub(crate) use snapshot::SnapshotRevision;
pub use snapshot::{DocumentChunk, DocumentChunks, DocumentSnapshot};
#[cfg(test)]
pub(crate) use state::take_tab_character_scans;
pub use state::{
    BufferFreshness, BufferId, BufferState, BufferViewStatus, DiskFileState, RestoredBufferState,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct BufferLength {
    pub(crate) bytes: usize,
    pub(crate) chars: usize,
    pub(crate) lines: usize,
}

impl BufferLength {
    pub(crate) fn from_metrics(metrics: PieceTreeMetrics, lines: usize) -> Self {
        Self {
            bytes: metrics.bytes,
            chars: metrics.chars,
            lines,
        }
    }
}
