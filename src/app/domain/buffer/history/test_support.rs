//! Importing persisted history entries, which only tests do.
use super::{
    ByteSpan, PersistedCursorRange, PersistedHistoryEdit, PersistedHistoryEntry, PieceBuffer,
    PieceHistoryEdit, PieceHistoryEntry, fingerprint_parts,
};
use crate::app::domain::{CharCursor, CursorRange};

impl PieceHistoryEntry {
    pub(crate) fn is_undone(&self) -> bool {
        self.flags.undone
    }
}

impl PersistedHistoryEdit {
    #[must_use]
    pub(crate) fn has_all_payloads(&self) -> bool {
        match self {
            Self::Inserted {
                inserted_payload, ..
            } => inserted_payload.is_some(),
            Self::Deleted {
                deleted_payload, ..
            } => deleted_payload.is_some(),
            Self::Replaced {
                deleted_payload,
                inserted_payload,
                ..
            } => deleted_payload.is_some() && inserted_payload.is_some(),
        }
    }

    /// Reconstruct a piece-tree edit. `append_text` is the caller's
    /// span-allocator (typically `tree.append_history_text(text, source)`).
    pub(crate) fn into_piece(
        self,
        mut append_text: impl FnMut(&str) -> ByteSpan,
    ) -> PieceHistoryEdit {
        let span_or_empty = |payload: Option<String>, append: &mut dyn FnMut(&str) -> ByteSpan| {
            payload.as_deref().map_or_else(empty_byte_span, append)
        };
        let span_vec = |payload: Option<String>, append: &mut dyn FnMut(&str) -> ByteSpan| {
            payload
                .as_deref()
                .map(append)
                .map_or_default(|span| vec![span])
        };
        match self {
            Self::Inserted {
                start_char,
                inserted_payload,
                ..
            } => PieceHistoryEdit::Inserted {
                start_char,
                span: span_or_empty(inserted_payload, &mut append_text),
            },
            Self::Deleted {
                start_char,
                deleted_payload,
                ..
            } => PieceHistoryEdit::Deleted {
                start_char,
                spans: span_vec(deleted_payload, &mut append_text),
            },
            Self::Replaced {
                start_char,
                deleted_payload,
                inserted_payload,
                ..
            } => PieceHistoryEdit::Replaced {
                start_char,
                deleted: span_vec(deleted_payload, &mut append_text),
                inserted: span_or_empty(inserted_payload, &mut append_text),
            },
        }
    }
}

impl PersistedHistoryEntry {
    /// Validate the complete reversible payload before importing any spans.
    #[must_use]
    pub(crate) fn payloads_valid(&self) -> bool {
        let mut parts = Vec::new();
        for edit in &self.edits {
            let pairs = match edit {
                PersistedHistoryEdit::Inserted {
                    inserted_len,
                    inserted_payload,
                    ..
                } => vec![(*inserted_len, inserted_payload)],
                PersistedHistoryEdit::Deleted {
                    deleted_len,
                    deleted_payload,
                    ..
                } => vec![(*deleted_len, deleted_payload)],
                PersistedHistoryEdit::Replaced {
                    deleted_len,
                    deleted_payload,
                    inserted_len,
                    inserted_payload,
                    ..
                } => vec![
                    (*deleted_len, deleted_payload),
                    (*inserted_len, inserted_payload),
                ],
            };
            for (len, payload) in pairs {
                let Some(text) = payload.as_deref() else {
                    return false;
                };
                if text.chars().count() as u64 != len {
                    return false;
                }
                parts.push(text);
            }
        }
        self.flags.replayable && fingerprint_parts(parts) == self.fingerprint
    }

    pub(crate) fn has_all_payloads(&self) -> bool {
        self.edits
            .iter()
            .all(PersistedHistoryEdit::has_all_payloads)
    }
}

fn empty_byte_span() -> ByteSpan {
    ByteSpan {
        buffer: PieceBuffer::Add,
        start_byte: 0,
        byte_len: 0,
        char_len: 0,
    }
}

pub(crate) fn restore_cursor_range(range: PersistedCursorRange) -> CursorRange {
    CursorRange {
        primary: CharCursor {
            index: range.primary_index,
            prefer_next_row: range.primary_prefer_next_row,
        },
        secondary: CharCursor {
            index: range.secondary_index,
            prefer_next_row: range.secondary_prefer_next_row,
        },
    }
}
