use super::super::{ByteSpan, PieceHistoryEdits, PieceHistoryFlags, next_text_history_global_seq};
use super::{
    CursorRange, OperationDirection, PieceHistoryEdit, PieceHistoryEntry, PieceSource,
    TextDocument, TextDocumentOperationRecord, TextHistoryApplyError,
};
use std::ops::Range;

impl TextDocument {
    pub(super) fn record_initial_content(&mut self) {
        let mut start = 0;
        let edits: PieceHistoryEdits = self
            .byte_spans_for_range(0..self.piece_tree().len_chars())
            .into_iter()
            .map(|span| {
                let edit = PieceHistoryEdit::Inserted {
                    start_char: start,
                    span,
                };
                start += span.char_len;
                edit
            })
            .collect();
        if edits.is_empty() {
            return;
        }
        let entry = PieceHistoryEntry {
            id: self.history.next_id,
            parent_id: 0,
            edited_at: 0,
            global_seq: next_text_history_global_seq(),
            source: PieceSource::Load,

            summary: "Initial contents".into(),
            edits,
            flags: PieceHistoryFlags {
                undone: false,
                replayable: true,
            },
            previous_selection: CursorRange::default(),
            next_selection: CursorRange::default(),
        };
        self.history.next_id += 1;
        self.history.byte_usage += entry.byte_cost();
        assert!(self.history.tree.append(entry.id));
        self.history.entries.push(entry);
        self.advance_history_revision();
    }

    pub(super) fn refresh_tree_flags(&mut self) {
        let applied: std::collections::HashSet<_> = self.history.tree.route()
            [..self.history.tree.position()]
            .iter()
            .copied()
            .collect();
        for index in 0..self.history.entries.len() {
            let entry = &mut self.history.entries[index];
            entry.flags.undone = !applied.contains(&entry.id);
        }
    }

    pub(super) fn replay_history_node(
        &mut self,
        id: u64,
        direction: OperationDirection,
    ) -> Result<(CursorRange, Option<TextDocumentOperationRecord>), TextHistoryApplyError> {
        let index = self
            .history
            .entries
            .binary_search_by_key(&id, |e| e.id)
            .map_err(|_| TextHistoryApplyError::OutOfBounds)?;
        let entry = &self.history.entries[index];
        if !entry.flags.replayable {
            return Err(TextHistoryApplyError::Conflict);
        }
        let selection = match direction {
            OperationDirection::Undo => entry.previous_selection,
            OperationDirection::Redo => entry.next_selection,
        };
        let record = if entry.byte_cost() <= 256 * 1024 {
            let _pin = self
                .piece_tree()
                .pin_history_spans(entry.edits.iter().flat_map(PieceHistoryEdit::spans))
                .map_err(|_| TextHistoryApplyError::Conflict)?;
            Some(self.operation_from_history_entry(entry))
        } else {
            None
        };
        let stored = entry.edits.clone();
        let mut edits = stored.iter();
        while let Some(edit) = match direction {
            OperationDirection::Undo => edits.next_back(),
            OperationDirection::Redo => edits.next(),
        } {
            self.replay_history_edit(edit, direction)?;
        }
        Ok((selection, record))
    }

    /// Replaces the text one stored edit expects, once it is found there,
    /// with the edit's other side.
    #[inline]
    fn replay_history_edit(
        &mut self,
        edit: &PieceHistoryEdit,
        direction: OperationDirection,
    ) -> Result<(), TextHistoryApplyError> {
        let inserted = edit.inserted_span();
        let (expected, replacement) = match direction {
            OperationDirection::Undo => (inserted.as_slice(), edit.deleted_spans()),
            OperationDirection::Redo => (edit.deleted_spans(), inserted.as_slice()),
        };
        let range = history_edit_range(edit.start_char(), expected, self.piece_tree().len_chars())
            .ok_or(TextHistoryApplyError::OutOfBounds)?;
        if !self
            .piece_tree()
            .matches_history_range(range.clone(), expected)
            .map_err(|_| TextHistoryApplyError::Conflict)?
        {
            return Err(TextHistoryApplyError::Conflict);
        }
        let _pin = self
            .piece_tree()
            .pin_edit_boundaries(range.clone())
            .map_err(|_| TextHistoryApplyError::Conflict)?;
        let removed_breaks = self.fence_removed_breaks(&range);
        let tree = std::sync::Arc::make_mut(&mut self.content.piece_tree);
        tree.remove_char_range(range.clone());
        tree.insert_history_spans(range.start, replacement)
            .map_err(|_| TextHistoryApplyError::Conflict)?;
        if let Some(removed_breaks) = removed_breaks {
            let inserted = replacement
                .iter()
                .map(|span| usize::try_from(span.char_len).unwrap_or(usize::MAX))
                .fold(0, usize::saturating_add);
            self.record_fence_edit(
                range.start,
                removed_breaks,
                super::FenceInserted::Chars(inserted),
            );
        }
        Ok(())
    }
}

/// The chars `expected` covers from `start_char`, when they lie inside a
/// text of `len_chars`.
fn history_edit_range(
    start_char: u64,
    expected: &[ByteSpan],
    len_chars: usize,
) -> Option<Range<usize>> {
    let start = usize::try_from(start_char).ok()?;
    let count = expected.iter().try_fold(0usize, |n, s| {
        usize::try_from(s.char_len)
            .ok()
            .and_then(|v| n.checked_add(v))
    })?;
    let end = start.checked_add(count)?;
    (end <= len_chars).then_some(start..end)
}

/// Stored spans an entry's replay must visit.
pub(super) fn replay_span_count(entry: &PieceHistoryEntry) -> usize {
    entry.edits.iter().fold(0usize, |spans, edit| {
        spans.saturating_add(match edit {
            PieceHistoryEdit::Inserted { .. } => 1,
            PieceHistoryEdit::Deleted { spans, .. } => spans.len(),
            PieceHistoryEdit::Replaced { deleted, .. } => deleted.len() + 1,
        })
    })
}
