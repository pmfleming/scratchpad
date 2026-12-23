mod budget;
mod coalescing;
#[cfg(test)]
pub(crate) mod test_support;

pub use budget::TextHistoryBudget;
#[cfg(test)]
pub(crate) use coalescing::TEXT_HISTORY_SOFT_DIVIDER_PAUSE;
pub(crate) use coalescing::{CoalescedEdit, coalesced_local_edit_record, entry_sealed_by_divider};

use super::piece_tree::{PieceBuffer, PieceTreeLite};
use crate::app::domain::CursorRange;
use smallvec::SmallVec;
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) type PieceHistoryEdits = SmallVec<[PieceHistoryEdit; 1]>;

static NEXT_TEXT_HISTORY_GLOBAL_SEQ: AtomicU64 = AtomicU64::new(1);

pub(crate) const TEXT_HISTORY_COALESCE_WINDOW: std::time::Duration =
    std::time::Duration::from_millis(1200);
pub(crate) const TEXT_HISTORY_PREVIEW_MAX_CHARS: usize = 80;
#[cfg(test)]
pub(crate) const TEXT_HISTORY_ROOT_CHECKPOINT_MIN_BYTES: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct PieceHistoryFlags {
    pub(crate) undone: bool,
    pub(crate) replayable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PieceHistoryEdit {
    Inserted {
        start_char: u64,
        span: ByteSpan,
    },
    Deleted {
        start_char: u64,
        spans: Vec<ByteSpan>,
    },
    Replaced {
        start_char: u64,
        deleted: Vec<ByteSpan>,
        inserted: ByteSpan,
    },
}

#[derive(Clone, Debug)]
pub struct PieceHistoryEntry {
    pub(crate) id: u64,
    pub(crate) parent_id: u64,
    pub(crate) edited_at: u64,
    pub(crate) global_seq: u64,
    pub source: PieceSource,
    pub(crate) summary: String,
    pub(crate) edits: PieceHistoryEdits,
    pub(crate) flags: PieceHistoryFlags,
    pub(crate) previous_selection: CursorRange,
    pub(crate) next_selection: CursorRange,
}

impl PieceHistoryEdit {
    pub(crate) fn start_char(&self) -> u64 {
        match self {
            Self::Inserted { start_char, .. }
            | Self::Deleted { start_char, .. }
            | Self::Replaced { start_char, .. } => *start_char,
        }
    }

    pub(crate) fn deleted_spans(&self) -> &[ByteSpan] {
        match self {
            Self::Inserted { .. } => &[],
            Self::Deleted { spans, .. } => spans,
            Self::Replaced { deleted, .. } => deleted,
        }
    }

    pub(crate) fn inserted_span(&self) -> Option<ByteSpan> {
        match self {
            Self::Inserted { span, .. } => Some(*span),
            Self::Deleted { .. } => None,
            Self::Replaced { inserted, .. } => Some(*inserted),
        }
    }

    /// All byte spans this edit references, in fingerprint order
    /// (deleted spans first, then any inserted span).
    pub(crate) fn spans(&self) -> impl Iterator<Item = ByteSpan> + '_ {
        self.deleted_spans()
            .iter()
            .copied()
            .chain(self.inserted_span())
    }
}

/// Exact, bounded payload used only for history labels, never replay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HistoryPreview {
    pub(crate) inserted: bool,
    pub(crate) text: String,
}

impl HistoryPreview {
    pub(crate) const MAX_BYTES: u64 = 256;

    /// Summaries flatten line endings, so whitespace must be read from the span.
    /// Ordinary text and multi-range edits need no payload for their labels.
    pub(crate) fn needed(source: PieceSource, summary: &str) -> bool {
        if matches!(source, PieceSource::Load | PieceSource::External) {
            return false;
        }
        summary == "Replace match"
            || summary.split_once('"').is_some_and(|(_, text)| {
                let text = text.trim_suffix('"').trim_suffix("...");
                !text.is_empty() && text.chars().all(char::is_whitespace)
            })
    }
}

impl PieceHistoryEntry {
    pub(crate) fn label_preview(&self, tree: &PieceTreeLite) -> Option<HistoryPreview> {
        if !HistoryPreview::needed(self.source, &self.summary) {
            return None;
        }
        let [edit] = self.edits.as_slice() else {
            return None;
        };
        let mut spans = edit.spans();
        let span = spans.next()?;
        if spans.next().is_some() || span.byte_len > HistoryPreview::MAX_BYTES {
            return None;
        }
        Some(HistoryPreview {
            inserted: edit.inserted_span().is_some(),
            text: tree.text_for_span(span).to_string(),
        })
    }

    pub(crate) fn byte_cost(&self) -> usize {
        let edit_bytes: usize = self
            .edits
            .iter()
            .flat_map(PieceHistoryEdit::spans)
            .map(|span| span.byte_len as usize)
            .sum();
        std::mem::size_of::<Self>() + edit_bytes
    }
}

pub(crate) fn next_text_history_global_seq() -> u64 {
    NEXT_TEXT_HISTORY_GLOBAL_SEQ.fetch_add(1, Ordering::Relaxed)
}

pub(crate) fn register_text_history_global_seq(seq: u64) {
    let mut current = NEXT_TEXT_HISTORY_GLOBAL_SEQ.load(Ordering::Relaxed);
    while current <= seq {
        match NEXT_TEXT_HISTORY_GLOBAL_SEQ.compare_exchange_weak(
            current,
            seq.saturating_add(1),
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => break,
            Err(next_current) => current = next_current,
        }
    }
}

pub(crate) fn preview_text(text: &str) -> String {
    preview_text_parts([text])
}

/// Flatten and truncate without allocating or scanning the remainder of an edit.
pub(crate) fn preview_text_parts(parts: impl IntoIterator<Item = impl AsRef<str>>) -> String {
    let mut preview = String::new();
    let mut count = 0;
    for part in parts {
        for ch in part.as_ref().chars() {
            if count == TEXT_HISTORY_PREVIEW_MAX_CHARS {
                preview.push_str("...");
                return preview;
            }
            preview.push(if matches!(ch, '\r' | '\n') { ' ' } else { ch });
            count += 1;
        }
    }
    preview
}

pub(crate) fn fingerprint_parts(parts: impl IntoIterator<Item = impl AsRef<str>>) -> u64 {
    let mut hasher = blake3::Hasher::new();
    for part in parts {
        hasher.update(part.as_ref().as_bytes());
        hasher.update(&[255]);
    }
    short_digest(&hasher.finalize())
}

/// The first eight bytes of `digest`, as a number.
pub(crate) fn short_digest(digest: &blake3::Hash) -> u64 {
    let [a, b, c, d, e, f, g, h, ..] = *digest.as_bytes();
    u64::from_le_bytes([a, b, c, d, e, f, g, h])
}

// =============================================================================
// Operation records and direction
// =============================================================================

#[derive(Clone, Copy)]
pub(crate) enum OperationDirection {
    Undo,
    Redo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextHistoryApplyError {
    OutOfBounds,
    Conflict,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextDocumentEditOperation {
    pub start_char: usize,
    pub deleted_text: String,
    pub inserted_text: String,
    pub deleted_spans: Vec<ByteSpan>,
}

/// Editor input before it is recorded in document history.
#[derive(Clone, Debug, PartialEq)]
pub struct OperationRecord {
    pub previous_cursor: CursorRange,
    pub next_cursor: CursorRange,
    pub edits: Vec<TextDocumentEditOperation>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TextDocumentOperationRecord {
    pub(crate) previous_selection: CursorRange,
    pub(crate) next_selection: CursorRange,
    pub(crate) edits: Vec<TextDocumentEditOperation>,
}

pub(crate) fn deleted_spans_or_payload(
    tree: &mut PieceTreeLite,
    edit: &TextDocumentEditOperation,
    source: PieceSource,
) -> Vec<ByteSpan> {
    if !edit.deleted_spans.is_empty() {
        return edit.deleted_spans.clone();
    }
    vec![tree.append_history_text(&edit.deleted_text, source)]
}

// =============================================================================
// Operation summary
// =============================================================================

pub(crate) fn operation_summary(
    source: PieceSource,
    operation: &TextDocumentOperationRecord,
) -> String {
    if source == PieceSource::External {
        return "External changes loaded".to_owned();
    }
    let edit_count = operation.edits.len();
    if source == PieceSource::SearchReplace {
        return if edit_count == 1 {
            "Replace match".to_owned()
        } else {
            format!("Replace {edit_count} matches")
        };
    }

    let first_edit = operation.edits.first();
    if source == PieceSource::Paste {
        return first_edit.map_or_else(
            || "Paste".to_owned(),
            |edit| format!("Paste \"{}\"", preview_text(&edit.inserted_text)),
        );
    }
    if source == PieceSource::Cut {
        return first_edit.map_or_else(
            || "Cut".to_owned(),
            |edit| format!("Cut \"{}\"", preview_text(&edit.deleted_text)),
        );
    }
    let [edit] = operation.edits.as_slice() else {
        return format!("Edit {edit_count} ranges");
    };
    match (edit.deleted_text.is_empty(), edit.inserted_text.is_empty()) {
        (true, false) => format!("Insert \"{}\"", preview_text(&edit.inserted_text)),
        (false, true) => format!("Delete \"{}\"", preview_text(&edit.deleted_text)),
        (false, false) => format!("Replace with \"{}\"", preview_text(&edit.inserted_text)),
        (true, true) => "Edit".to_owned(),
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum PieceSource {
    #[default]
    Load,
    Edit,
    Paste,
    Cut,
    SearchReplace,
    External,
}

impl PieceSource {
    /// The name serde gives it, which is how sessions store it.
    #[must_use]
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Load => "load",
            Self::Edit => "edit",
            Self::Paste => "paste",
            Self::Cut => "cut",
            Self::SearchReplace => "search_replace",
            Self::External => "external",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct ByteSpan {
    pub(crate) buffer: PieceBuffer,
    pub(crate) start_byte: u64,
    pub(crate) byte_len: u64,
    pub(crate) char_len: u64,
}

impl ByteSpan {
    pub(crate) fn byte_end(self) -> u64 {
        self.start_byte.saturating_add(self.byte_len)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct PersistedCursorRange {
    pub(crate) primary_index: usize,
    pub(crate) primary_prefer_next_row: bool,
    pub(crate) secondary_index: usize,
    pub(crate) secondary_prefer_next_row: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PersistedHistoryEntry {
    pub(crate) id: u64,
    pub(crate) parent_id: u64,
    pub(crate) edited_at: u64,
    pub(crate) current: bool,
    pub(crate) selected_tip: bool,
    pub(crate) global_seq: u64,
    pub(crate) source: PieceSource,
    pub(crate) fingerprint: u64,
    #[serde(default)]
    pub(crate) summary: String,
    pub(crate) flags: PieceHistoryFlags,
    pub(crate) previous_selection: PersistedCursorRange,
    pub(crate) next_selection: PersistedCursorRange,
    pub(crate) edits: Vec<PersistedHistoryEdit>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PersistedHistoryEdit {
    Inserted {
        start_char: u64,
        inserted_len: u64,
        inserted_payload: Option<String>,
    },
    Deleted {
        start_char: u64,
        deleted_len: u64,
        deleted_payload: Option<String>,
    },
    Replaced {
        start_char: u64,
        deleted_len: u64,
        inserted_len: u64,
        deleted_payload: Option<String>,
        inserted_payload: Option<String>,
    },
}

impl PersistedHistoryEdit {
    pub(crate) fn payload_bytes(&self) -> usize {
        match self {
            Self::Inserted {
                inserted_payload, ..
            } => inserted_payload.as_ref().map_or_default(String::len),
            Self::Deleted {
                deleted_payload, ..
            } => deleted_payload.as_ref().map_or_default(String::len),
            Self::Replaced {
                deleted_payload,
                inserted_payload,
                ..
            } => {
                deleted_payload.as_ref().map_or_default(String::len)
                    + inserted_payload.as_ref().map_or_default(String::len)
            }
        }
    }
}

impl PersistedHistoryEntry {
    pub fn payload_bytes(&self) -> usize {
        self.edits
            .iter()
            .map(PersistedHistoryEdit::payload_bytes)
            .sum()
    }
}

impl PieceHistoryEdit {
    /// Build a persisted form. `text_for_span` is the caller's view onto a
    /// byte span (typically `tree.text_for_span(...)`).
    pub(crate) fn to_persisted(
        &self,
        mut text_for_span: impl FnMut(ByteSpan) -> String,
    ) -> PersistedHistoryEdit {
        match self {
            PieceHistoryEdit::Inserted { start_char, span } => {
                let text = text_for_span(*span);
                PersistedHistoryEdit::Inserted {
                    start_char: *start_char,
                    inserted_len: char_len_u64(&text),
                    inserted_payload: Some(text),
                }
            }
            PieceHistoryEdit::Deleted { start_char, spans } => {
                let text = spans
                    .iter()
                    .copied()
                    .map(&mut text_for_span)
                    .collect::<String>();
                PersistedHistoryEdit::Deleted {
                    start_char: *start_char,
                    deleted_len: char_len_u64(&text),
                    deleted_payload: Some(text),
                }
            }
            PieceHistoryEdit::Replaced {
                start_char,
                deleted,
                inserted,
            } => {
                let deleted_text = deleted
                    .iter()
                    .copied()
                    .map(&mut text_for_span)
                    .collect::<String>();
                let inserted_text = text_for_span(*inserted);
                PersistedHistoryEdit::Replaced {
                    start_char: *start_char,
                    deleted_len: char_len_u64(&deleted_text),
                    inserted_len: char_len_u64(&inserted_text),
                    deleted_payload: Some(deleted_text),
                    inserted_payload: Some(inserted_text),
                }
            }
        }
    }
}

pub(crate) fn persist_cursor_range(range: CursorRange) -> PersistedCursorRange {
    PersistedCursorRange {
        primary_index: range.primary.index,
        primary_prefer_next_row: range.primary.prefer_next_row,
        secondary_index: range.secondary.index,
        secondary_prefer_next_row: range.secondary.prefer_next_row,
    }
}

fn char_len_u64(text: &str) -> u64 {
    text.chars().count() as u64
}
