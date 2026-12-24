//! Text replacements, each applied whole or not at all.
//!
//! A replacement is decided before anything changes: the read fault is
//! checked and the text at every edited range is pinned. After that, deleting,
//! inserting and recording the undo operation cannot fail. They do not
//! consult the read fault again: it is shared with every reader of the
//! document's text (background scans and saves of snapshots), and one of them
//! recording a fault halfway through would otherwise stop the operation after
//! its deletion, leaving a bare deletion that was reported as success. Such a
//! fault stops the next operation instead.
use super::fence_log::FenceInserted;
use super::{
    CursorRange, LineEndingStyle, PieceSource, TextDocument, TextDocumentEditOperation,
    TextDocumentOperationRecord, TextReplacementError, TextReplacements,
};
use crate::app::domain::CharCursor;
use crate::app::domain::buffer::{TextPin, normalize_inserted_text_line_endings};
use std::borrow::Cow;
use std::io;
use std::ops::Range;
use std::sync::Arc;

/// What a set of replacements did.
pub(crate) struct AppliedReplacements {
    pub(crate) selection: CursorRange,
    /// The characters each replacement inserted, in the order given.
    pub(crate) inserted_chars: Vec<usize>,
}

/// The caret behind the first of the inserted texts.
pub(super) fn cursor_after(
    replacements: TextReplacements<'_>,
    inserted_chars: &[usize],
) -> CursorRange {
    let start = replacements.first().map_or(0, |(range, _)| range.start);
    let inserted = inserted_chars.first().copied().unwrap_or_default();
    CursorRange::one(CharCursor::new(start + inserted))
}

impl TextDocument {
    /// Inserted line endings become `line_ending`, or stay as given with
    /// `None`.
    pub(super) fn replace_char_ranges(
        &mut self,
        replacements: TextReplacements<'_>,
        (previous_selection, next_selection): (CursorRange, CursorRange),
        source: PieceSource,
        line_ending: Option<LineEndingStyle>,
    ) -> Result<(), TextReplacementError> {
        if replacements.is_empty() {
            return Ok(());
        }

        self.check_replaceable(replacements)?;
        if is_bulk(replacements) {
            if line_ending.is_none() {
                return Err(TextReplacementError::BulkRefused);
            }
            let selections = (previous_selection, Some(next_selection));
            return self
                .replace_references(replacements, selections, source, line_ending)
                .map(|_| ());
        }
        let pin = self
            .pin_ranges(replacements.iter().map(|(range, _)| range.clone()))
            .map_err(|_| TextReplacementError::StorageUnreadable)?;
        let mut operation_record = TextDocumentOperationRecord {
            previous_selection,
            next_selection,
            edits: Vec::with_capacity(replacements.len()),
        };
        for (range, replacement) in replacements {
            let normalized = match line_ending {
                Some(style) => normalize_inserted_text_line_endings(replacement, style),
                None => Cow::Borrowed(replacement.as_str()),
            };
            let edit = self.replace_pinned(range.clone(), normalized, source, &pin);
            operation_record.edits.push(edit);
        }
        self.record_applied_operation(operation_record, source);
        Ok(())
    }

    /// Replacements of any size whose text already has the line endings of
    /// the document. Without `next` the caret goes behind the first of the
    /// inserted texts, which only this has counted.
    pub(crate) fn replace_with_prepared_text(
        &mut self,
        replacements: TextReplacements<'_>,
        (previous, next): (CursorRange, Option<CursorRange>),
        source: PieceSource,
    ) -> Result<AppliedReplacements, TextReplacementError> {
        if is_bulk(replacements) {
            self.check_replaceable(replacements)?;
            return self.replace_references(replacements, (previous, next), source, None);
        }
        let inserted_chars: Vec<usize> = replacements
            .iter()
            .map(|(_, text)| text.chars().count())
            .collect();
        let selection = next.unwrap_or_else(|| cursor_after(replacements, &inserted_chars));
        self.replace_char_ranges(replacements, (previous, selection), source, None)?;
        Ok(AppliedReplacements {
            selection,
            inserted_chars,
        })
    }

    fn check_replaceable(
        &self,
        replacements: TextReplacements<'_>,
    ) -> Result<(), TextReplacementError> {
        validate_replacements(replacements, self.content.piece_tree.len_chars())?;
        if self.piece_tree().read_fault().is_some() {
            return Err(TextReplacementError::StorageUnreadable);
        }
        Ok(())
    }

    /// One pin over the text at every range.
    pub(super) fn pin_ranges(
        &self,
        ranges: impl Iterator<Item = Range<usize>>,
    ) -> io::Result<TextPin> {
        let mut pin = TextPin::default();
        for range in ranges {
            pin.extend(self.piece_tree().pin_range(range)?);
        }
        Ok(pin)
    }

    /// Replaces `range` with `text`, under `pin`, which holds the text at
    /// the range (both its ends). Cannot fail. Returns the edit for the undo
    /// record.
    pub(super) fn replace_pinned(
        &mut self,
        range: Range<usize>,
        text: Cow<'_, str>,
        source: PieceSource,
        pin: &TextPin,
    ) -> TextDocumentEditOperation {
        let (deleted_text, deleted_spans) = if range.is_empty() {
            (String::new(), Vec::new())
        } else {
            let tree = &self.content.piece_tree;
            (
                tree.extract_range_with_capacity(range.clone(), range.len()),
                self.byte_spans_for_range(range.clone()),
            )
        };
        self.delete_pinned(range.clone(), pin);
        self.insert_pinned(&text, range.start, source, pin);
        TextDocumentEditOperation {
            start_char: range.start,
            deleted_text,
            inserted_text: text.into_owned(),
            deleted_spans,
        }
    }

    // --- Native editor direct mutation API ---

    pub(super) fn insert_raw_text_with_source(
        &mut self,
        text: &str,
        char_index: usize,
        source: PieceSource,
    ) {
        if self.piece_tree().read_fault().is_some() {
            return;
        }
        let Ok(pin) = self.piece_tree().pin_range(char_index..char_index) else {
            return;
        };
        self.insert_pinned(text, char_index, source, &pin);
    }

    /// Inserts under `pin`, which holds the text around `char_index`.
    fn insert_pinned(&mut self, text: &str, char_index: usize, source: PieceSource, pin: &TextPin) {
        if text.is_empty() {
            // Nothing to insert: do not copy a shared tree for it.
            return;
        }
        // Nothing to record unless Markdown is on or changes are shown.
        let probe = self.before_edit(&(char_index..char_index), true);
        let inserted = Arc::make_mut(&mut self.content.piece_tree)
            .insert_pinned_with_source(char_index, text, source, pin);
        if inserted > 0 {
            self.after_edit(probe, char_index, FenceInserted::Text(text), inserted);
        }
    }

    pub(super) fn delete_char_range_internal(&mut self, char_range: Range<usize>) {
        if self.piece_tree().read_fault().is_some() {
            return;
        }
        let Ok(pin) = self.piece_tree().pin_range(char_range.clone()) else {
            return;
        };
        assert!(
            char_range.start <= char_range.end,
            "start must be <= end, but got {char_range:?}"
        );
        self.delete_pinned(char_range, &pin);
    }

    /// Deletes under `pin`, which holds the text at both ends of `char_range`.
    fn delete_pinned(&mut self, char_range: Range<usize>, pin: &TextPin) {
        if char_range.is_empty() {
            return;
        }
        // Nothing to record unless Markdown is on or changes are shown.
        let probe = self.before_edit(&char_range, true);
        Arc::make_mut(&mut self.content.piece_tree)
            .remove_pinned_char_range(char_range.clone(), pin);
        #[cfg(test)]
        fault_injection::after_deletion(self.piece_tree());
        self.after_edit(probe, char_range.start, FenceInserted::Text(""), 0);
    }
}

pub(super) fn validate_replacements(
    replacements: TextReplacements<'_>,
    text_char_len: usize,
) -> Result<(), TextReplacementError> {
    let mut previous_start = text_char_len;

    for (range, _) in replacements {
        if range.start > range.end {
            return Err(TextReplacementError::InvalidRange);
        }
        if range.end > text_char_len {
            return Err(TextReplacementError::OutOfBounds);
        }
        if range.start > previous_start {
            return Err(TextReplacementError::NotDescending);
        }
        if range.end > previous_start {
            return Err(TextReplacementError::OverlappingRanges);
        }
        previous_start = range.start;
    }

    Ok(())
}

/// Too many or too large replacements to keep their text in the undo
/// record: they are recorded by reference.
fn is_bulk(replacements: TextReplacements<'_>) -> bool {
    replacements.len() > 256
        || replacements
            .iter()
            .any(|(range, text)| range.len() >= 64 * 1024 || text.len() >= 256 * 1024)
}

/// Stands in for another reader of the document's text recording a read
/// fault while an edit is under way.
#[cfg(test)]
pub(crate) mod fault_injection {
    use crate::app::domain::buffer::PieceTreeLite;
    use std::cell::Cell;

    thread_local! {
        static AFTER_DELETION: Cell<bool> = const { Cell::new(false) };
    }

    /// The next deletion on this thread records a read fault right after it
    /// removes its text.
    pub(crate) fn fault_after_next_deletion() {
        AFTER_DELETION.set(true);
    }

    pub(super) fn after_deletion(tree: &PieceTreeLite) {
        if AFTER_DELETION.replace(false) {
            tree.inject_read_failure_for_test();
        }
    }
}
