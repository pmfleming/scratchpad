use super::{
    BufferState, BufferTextMetadata, IncrementalMetadataEdit, IncrementalMetadataUpdate,
    LineEndingStyle, TextArtifactSummary, TextDocumentOperationRecord, TextFormatMetadata,
    buffer_text_metadata_from_edit, buffer_text_metadata_from_piece_tree,
};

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
    pub fn refresh_text_metadata_after_operation(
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
    pub fn encoding_compliance_refresh_needed(&self) -> bool {
        self.refresh.encoding_compliance_stale
    }

    #[must_use]
    pub fn text_metadata_refresh_needed(&self) -> bool {
        self.refresh.text_metadata_refresh_stale
    }

    pub fn apply_encoding_compliance_refresh(&mut self, revision: u64, has_non_compliant: bool) {
        if self.document_revision() != revision {
            return;
        }
        self.has_non_compliant_characters = has_non_compliant;
        self.refresh.encoding_compliance_stale = false;
    }

    pub fn apply_text_metadata_refresh(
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

    fn apply_text_metadata(&mut self, metadata: BufferTextMetadata) {
        self.apply_text_metadata_fields(metadata.artifact_summary, metadata.preferred_line_ending);
    }

    fn apply_text_metadata_fields(
        &mut self,
        artifact_summary: TextArtifactSummary,
        preferred_line_ending: LineEndingStyle,
    ) {
        self.artifact_summary = artifact_summary;
        self.document
            .set_preferred_line_ending(preferred_line_ending);
        if self.show_control_chars && !self.has_visible_control_substitutions() {
            self.show_control_chars = false;
        }
        self.refresh.text_metadata_refresh_stale = false;
        self.refresh.line_ending_metadata_exact = true;
        self.refresh.encoding_compliance_stale = true;
        // Whole-text metadata covers the operation that led here too.
        self.refresh.metadata_applied_for = Some(self.document.history_token());
    }

    pub(super) fn sync_document_preferred_line_ending(&mut self) {
        self.document
            .set_preferred_line_ending(self.format.preferred_line_ending_style());
    }

    fn can_skip_metadata_rescan(&self, operation: &TextDocumentOperationRecord) -> bool {
        self.format.is_ascii_subset
            && !self.artifact_summary.has_control_chars()
            && operation.edits.iter().all(|edit| {
                metadata_neutral_ascii_text(&edit.deleted_text)
                    && metadata_neutral_ascii_text(&edit.inserted_text)
            })
    }

    fn incremental_text_metadata_after_operation(
        &mut self,
        operation: &TextDocumentOperationRecord,
    ) -> Option<IncrementalMetadataUpdate> {
        if operation.edits.len() != 1 {
            return None;
        }

        let edit = operation.edits.first()?;
        let tree = self.document.piece_tree();
        let start_char = edit.start_char.min(tree.len_chars());
        let inserted_char_len = utf8_char_count(&edit.inserted_text);
        let previous_char = start_char
            .checked_sub(1)
            .and_then(|index| tree.char_at(index));
        let next_char = tree.char_at(start_char.saturating_add(inserted_char_len));

        buffer_text_metadata_from_edit(
            &self.artifact_summary,
            &mut self.format,
            IncrementalMetadataEdit {
                previous_char,
                deleted_text: &edit.deleted_text,
                inserted_text: &edit.inserted_text,
                next_char,
            },
        )
    }
}

fn metadata_neutral_ascii_text(text: &str) -> bool {
    text.bytes()
        .all(|byte| byte.is_ascii() && !matches!(byte, b'\n' | b'\r' | 0x00..=0x1F))
}

fn utf8_char_count(text: &str) -> usize {
    let bytes = text.as_bytes();
    if bytes.is_ascii() {
        return bytes.len();
    }
    bytes
        .iter()
        .filter(|byte| (*byte & 0b1100_0000) != 0b1000_0000)
        .count()
}

/// `record` (an operation as first made) as it was just applied: backwards,
/// its deleted and inserted text swapped, for an undo.
pub(super) fn as_applied(
    record: &TextDocumentOperationRecord,
    undo: bool,
) -> TextDocumentOperationRecord {
    let mut applied = record.clone();
    if undo {
        for edit in &mut applied.edits {
            std::mem::swap(&mut edit.deleted_text, &mut edit.inserted_text);
        }
    }
    applied
}
