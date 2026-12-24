//! Bulk edits retain references and small labels; deleted text is never flattened.
use super::super::{ByteSpan, PieceHistoryEdits, normalize_inserted_text_line_endings};
use super::replace::{AppliedReplacements, cursor_after};
use super::{
    CursorRange, LineEndingStyle, PieceHistoryEdit, PieceSource, TextDocument,
    TextDocumentEditOperation, TextDocumentOperationRecord, TextReplacementError, TextReplacements,
};
use std::borrow::Cow;
use std::ops::Range;
impl TextDocument {
    pub(crate) fn replace_document_references(
        &mut self,
        loaded: &Self,
        source: PieceSource,
    ) -> std::io::Result<()> {
        if self.piece_tree().read_fault().is_some() || loaded.piece_tree().read_fault().is_some() {
            return Err(std::io::Error::other("Replacement text is unreadable"));
        }
        if self.same_small_contents(loaded)? {
            return Ok(());
        }
        let before = self.content.clone();
        let lines = self.save_delta_probe(&(0..self.piece_tree().len_chars()), (false, false));
        let deleted = self
            .piece_tree()
            .reference_spans(0..self.piece_tree().len_chars())?;
        let inserted = self
            .piece_tree_mut()
            .adopt_visible(loaded.piece_tree())
            .inspect_err(|_| self.content = before)?;
        self.record_fence_rescan_from(0);
        if let Some(lines) = lines {
            self.record_save_delta(lines, 0, (None, self.piece_tree().len_chars()));
        }
        let mut edits = PieceHistoryEdits::new();
        push_reference_edits(&mut edits, 0, deleted, inserted);
        if !edits.is_empty() {
            let summary = match source {
                PieceSource::External => "External changes loaded",
                _ => "Loaded contents",
            };
            self.append_reference_entry(
                edits,
                CursorRange::default(),
                CursorRange::default(),
                source,
                summary.into(),
            );
        }
        Ok(())
    }

    /// Whether `loaded` holds the same text, decided only for small texts
    /// whose digests are cheap.
    fn same_small_contents(&self, loaded: &Self) -> std::io::Result<bool> {
        Ok(
            self.piece_tree().len_bytes() == loaded.piece_tree().len_bytes()
                && self.piece_tree().len_bytes() < 256 * 1024
                && self.try_content_digest()? == loaded.try_content_digest()?,
        )
    }

    /// As one undo operation from `previous` to `next`, or to the end of the
    /// first of the inserted texts. Their line endings become `line_ending`,
    /// or are already right with `None`.
    pub(super) fn replace_references(
        &mut self,
        replacements: TextReplacements<'_>,
        (previous, next): (CursorRange, Option<CursorRange>),
        source: PieceSource,
        line_ending: Option<LineEndingStyle>,
    ) -> Result<AppliedReplacements, TextReplacementError> {
        let original = self.content.clone();
        // One edit for the delta, from the first range to the last (they come
        // in descending order): the text after the last is left as it was.
        let covered = replacements.last().map_or(0, |(range, _)| range.start)
            ..replacements.first().map_or(0, |(range, _)| range.end);
        let after = self.piece_tree().len_chars() - covered.end;
        let lines = self.save_delta_probe(&covered, (false, false));
        let mut previews = Vec::new();
        let mut inserted_chars = Vec::with_capacity(replacements.len());
        let mut edits = PieceHistoryEdits::new();
        let result = replacements.iter().try_for_each(|(range, text)| {
            let text = match line_ending {
                Some(style) => normalize_inserted_text_line_endings(text, style),
                None => Cow::Borrowed(text.as_str()),
            };
            let (preview, chars) =
                self.replace_reference_range(range.clone(), &text, source, &mut edits)?;
            previews.push(preview);
            inserted_chars.push(chars);
            Ok(())
        });
        if let Err(cause) = result {
            self.content = original;
            return Err(cause);
        }
        let next = next.unwrap_or_else(|| cursor_after(replacements, &inserted_chars));
        if let Some(lines) = lines {
            let inserted = self.piece_tree().len_chars() - after - covered.start;
            self.record_save_delta(lines, covered.start, (None, inserted));
        }
        if !edits.is_empty() {
            let summary = super::super::history::operation_summary(
                source,
                &TextDocumentOperationRecord {
                    previous_selection: previous,
                    next_selection: next,
                    edits: previews,
                },
            );
            self.append_reference_entry(edits, previous, next, source, summary);
        }
        Ok(AppliedReplacements {
            selection: next,
            inserted_chars,
        })
    }
    /// Replaces one range, recording its removed and inserted spans in `edits`
    /// and returning the short preview shown in history summaries, and how many
    /// characters were inserted. The pieces count them; `text` can be very long.
    fn replace_reference_range(
        &mut self,
        range: Range<usize>,
        text: &str,
        source: PieceSource,
        edits: &mut PieceHistoryEdits,
    ) -> Result<(TextDocumentEditOperation, usize), TextReplacementError> {
        let deleted = self
            .piece_tree()
            .reference_spans(range.clone())
            .map_err(unreadable)?;
        let deleted_text = self.reference_preview(&range)?;
        let _pin = self
            .piece_tree()
            .pin_edit_boundaries(range.clone())
            .map_err(unreadable)?;
        self.fence_log_before_edit();
        self.piece_tree_mut().remove_char_range(range.clone());
        let count = self
            .piece_tree_mut()
            .insert_with_source(range.start, text, source);
        // A bulk edit: its text is not classified, the lines are rescanned.
        self.record_fence_rescan_from(range.start);
        if self.piece_tree().intake_error().is_some() {
            return Err(TextReplacementError::BulkRefused);
        }
        if self.piece_tree().read_fault().is_some() {
            return Err(TextReplacementError::StorageUnreadable);
        }
        let inserted = self
            .piece_tree()
            .reference_spans(range.start..range.start + count)
            .map_err(unreadable)?;
        let inserted = super::super::piece_tree::coalesce_spans(inserted);
        push_reference_edits(edits, range.start as u64, deleted, inserted);
        let preview = TextDocumentEditOperation {
            start_char: range.start,
            deleted_text,
            inserted_text: text.chars().take(PREVIEW_CHARS).collect(),
            deleted_spans: Vec::new(),
        };
        Ok((preview, count))
    }

    /// The first characters of `range`, read without flattening the rest.
    fn reference_preview(&self, range: &Range<usize>) -> Result<String, TextReplacementError> {
        let end = range.end.min(range.start.saturating_add(PREVIEW_CHARS));
        let mut preview = String::new();
        for span in self.piece_tree().try_spans_for_range(range.start..end) {
            preview.push_str(&span.map_err(unreadable)?.text);
        }
        Ok(preview)
    }

    pub(super) fn append_reference_entry(
        &mut self,
        edits: PieceHistoryEdits,
        previous: CursorRange,
        next: CursorRange,
        source: PieceSource,
        summary: String,
    ) {
        let entry = self.new_history_entry(source, summary, edits, previous, next);
        self.history.byte_usage += entry.byte_cost();
        assert!(self.history.tree.append(entry.id));
        self.history.entries.push(entry);
        self.history.latest_operation_record = None;
        self.seal_history_group();
        self.advance_history_revision();
    }
}

/// Characters of deleted and inserted text kept for the history summary.
const PREVIEW_CHARS: usize = 80;

fn unreadable(_: std::io::Error) -> TextReplacementError {
    TextReplacementError::StorageUnreadable
}

/// Records a deletion at `start_char`, then the inserted spans laid out from
/// the same position.
fn push_reference_edits(
    edits: &mut PieceHistoryEdits,
    start_char: u64,
    deleted: Vec<ByteSpan>,
    inserted: impl IntoIterator<Item = ByteSpan>,
) {
    if !deleted.is_empty() {
        edits.push(PieceHistoryEdit::Deleted {
            start_char,
            spans: deleted,
        });
    }
    let mut at = start_char;
    for span in inserted {
        edits.push(PieceHistoryEdit::Inserted {
            start_char: at,
            span,
        });
        at += span.char_len;
    }
}
