use super::{BufferLength, piece_tree::PieceTreeLite};
pub(crate) use incremental::{
    IncrementalMetadataEdit, IncrementalMetadataUpdate, buffer_text_metadata_from_edit,
};
pub(crate) use inspection::normalize_inserted_text_line_endings;
use inspection::{TextInspection, line_ending_style};
mod line_endings;

mod incremental;
mod inspection;
#[cfg(test)]
mod tests;
use encoding_rs::Encoding;
use line_endings::resolve_preferred_line_ending;
pub use line_endings::{LineEndingCounts, LineEndingStyle, platform_default_line_ending};
use serde::{Deserialize, Serialize};

pub(crate) fn display_line_count_from_piece_tree(tree: &PieceTreeLite) -> usize {
    tree.display_line_count()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BufferTextMetadata {
    pub(crate) line_count: usize,
    pub(crate) artifact_summary: TextArtifactSummary,
    pub(crate) preferred_line_ending: LineEndingStyle,
    pub(crate) has_non_compliant_characters: bool,
}

/// Inspects imported UTF-8 incrementally without retaining or rereading bodies.
pub(crate) struct StreamingTextInspector(inspection::StreamingInspectionState);
impl StreamingTextInspector {
    pub(crate) fn new() -> Self {
        Self(inspection::StreamingInspectionState::new())
    }
    pub(crate) fn observe(&mut self, text: &str) {
        self.0.observe(text);
    }
    pub(crate) fn finish(self) -> StreamedTextInspection {
        let (inspection, digest) = self.0.finish();
        StreamedTextInspection { inspection, digest }
    }
}
pub(crate) struct StreamedTextInspection {
    inspection: TextInspection,
    pub(crate) digest: String,
}
impl StreamedTextInspection {
    pub(crate) fn into_metadata(
        self,
        encoding_name: String,
        has_bom: bool,
        source: EncodingSource,
        warnings: bool,
    ) -> (TextFormatMetadata, BufferTextMetadata, String) {
        let format = TextFormatMetadata::from_inspection(
            self.inspection.clone(),
            encoding_name,
            has_bom,
            source,
            warnings,
        );
        let metadata = build_buffer_text_metadata(self.inspection, &format, false);
        (format, metadata, self.digest)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PieceTreeTextAnalysis {
    pub(crate) metadata: BufferTextMetadata,
    pub(crate) length: BufferLength,
}

pub(crate) fn buffer_text_metadata(
    text: &str,
    format: &mut TextFormatMetadata,
) -> BufferTextMetadata {
    let inspection = TextInspection::inspect(text);
    format.apply_inspection(&inspection);
    build_buffer_text_metadata(
        inspection,
        format,
        format.has_non_compliant_characters(text),
    )
}

pub(crate) fn detected_text_format_and_metadata(
    text: &str,
    encoding_name: String,
    has_bom: bool,
    encoding_source: EncodingSource,
    has_decoding_warnings: bool,
) -> (TextFormatMetadata, BufferTextMetadata) {
    let inspection = TextInspection::inspect(text);
    let format = TextFormatMetadata::from_inspection(
        inspection.clone(),
        encoding_name,
        has_bom,
        encoding_source,
        has_decoding_warnings,
    );
    let metadata = build_buffer_text_metadata(
        inspection,
        &format,
        format.has_non_compliant_characters(text),
    );
    (format, metadata)
}

pub(crate) fn buffer_text_metadata_from_piece_tree(
    tree: &PieceTreeLite,
    format: &mut TextFormatMetadata,
) -> std::io::Result<BufferTextMetadata> {
    Ok(try_analyze_piece_tree_text(tree, format)?.metadata)
}

pub(crate) fn try_analyze_piece_tree_text(
    tree: &PieceTreeLite,
    format: &mut TextFormatMetadata,
) -> std::io::Result<PieceTreeTextAnalysis> {
    let metrics = tree.metrics();
    let spans = tree.try_spans_for_range(0..metrics.chars);
    let inspection = TextInspection::try_inspect_span_refs(spans.map(|s| s.map(|s| s.text)))?;
    let length = BufferLength::from_metrics(
        metrics,
        display_line_count_from_piece_tree_inspection(&inspection, metrics.newlines),
    );
    format.apply_inspection(&inspection);
    let metadata = build_buffer_text_metadata(inspection, format, false);
    Ok(PieceTreeTextAnalysis { metadata, length })
}

/// Inspect the logical replacement result using the original spans and the
/// already-owned normalized input. Newly sealed bodies need not be read back.
pub(crate) fn metadata_after_replacements(
    tree: &PieceTreeLite,
    replacements: &[(std::ops::Range<usize>, String)],
    format: &mut TextFormatMetadata,
) -> std::io::Result<BufferTextMetadata> {
    let end = tree.len_chars();
    let mut previous_end = 0;
    for (range, _) in replacements.iter().rev() {
        if range.start < previous_end || range.start > range.end || range.end > end {
            return Err(std::io::Error::other("invalid replacement metadata ranges"));
        }
        previous_end = range.end;
    }
    let final_range = end..end;
    let mut previous_end = 0;
    let spans = replacements
        .iter()
        .rev()
        .map(|(range, text)| (range, text.as_str()))
        .chain(std::iter::once((&final_range, "")))
        .flat_map(|(range, text)| {
            let original = tree
                .try_spans_for_range(previous_end..range.start)
                .map(|span| span.map(|span| span.text));
            previous_end = range.end;
            original.chain(std::iter::once(Ok(super::PieceTreeText::borrowed(text))))
        });
    let inspection = TextInspection::try_inspect_span_refs(spans)?;
    format.apply_inspection(&inspection);
    Ok(build_buffer_text_metadata(inspection, format, false))
}

fn build_buffer_text_metadata(
    inspection: TextInspection,
    format: &TextFormatMetadata,
    has_non_compliant_characters: bool,
) -> BufferTextMetadata {
    buffer_text_metadata_parts(
        inspection.line_count,
        inspection.artifact_summary,
        format.preferred_line_ending_style(),
        has_non_compliant_characters,
    )
}

fn buffer_text_metadata_parts(
    line_count: usize,
    artifact_summary: TextArtifactSummary,
    preferred_line_ending: LineEndingStyle,
    has_non_compliant_characters: bool,
) -> BufferTextMetadata {
    BufferTextMetadata {
        line_count,
        artifact_summary,
        preferred_line_ending,
        has_non_compliant_characters,
    }
}

fn display_line_count_from_piece_tree_inspection(
    inspection: &TextInspection,
    newline_count: usize,
) -> usize {
    if !inspection.has_bytes {
        return 0;
    }

    newline_count + usize::from(!inspection.ends_with_lf)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EncodingSource {
    Bom,
    #[default]
    Heuristic,
    ExplicitUserChoice,
    DefaultForNewFile,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextFormatMetadata {
    pub encoding_name: String,
    pub has_bom: bool,
    pub(crate) line_endings: LineEndingStyle,
    pub(crate) line_ending_counts: LineEndingCounts,
    #[serde(default)]
    pub(crate) preferred_line_ending: LineEndingStyle,
    pub encoding_source: EncodingSource,
    pub(crate) is_ascii_subset: bool,
    pub(crate) has_decoding_warnings: bool,
}

fn holds_any_text(encoding: &'static Encoding) -> bool {
    encoding.output_encoding() == encoding_rs::UTF_8
}

impl TextFormatMetadata {
    #[cfg(test)]
    #[must_use]
    pub(crate) fn utf8_for_new_file(text: &str) -> Self {
        Self::from_inspection(
            TextInspection::inspect(text),
            "UTF-8".to_owned(),
            false,
            EncodingSource::DefaultForNewFile,
            false,
        )
    }

    #[must_use]
    pub fn detected(
        text: &str,
        encoding_name: String,
        has_bom: bool,
        encoding_source: EncodingSource,
        has_decoding_warnings: bool,
    ) -> Self {
        Self::from_inspection(
            TextInspection::inspect(text),
            encoding_name,
            has_bom,
            encoding_source,
            has_decoding_warnings,
        )
    }

    #[cfg(test)]
    pub(crate) fn refresh_from_text(&mut self, text: &str) {
        self.apply_inspection(&TextInspection::inspect(text));
    }

    #[must_use]
    pub(crate) fn encoding_label(&self) -> String {
        let base = match self.encoding_name.as_str() {
            "windows-1252" => "Windows-1252 (ANSI)".to_owned(),
            "UTF-8" => "UTF-8".to_owned(),
            "UTF-16LE" => "UTF-16LE".to_owned(),
            "UTF-16BE" => "UTF-16BE".to_owned(),
            other => other.to_owned(),
        };

        if self.has_bom {
            format!("{base} BOM")
        } else {
            base
        }
    }

    #[must_use]
    pub(crate) fn line_endings_label(&self) -> &'static str {
        self.line_endings.label()
    }

    #[must_use]
    pub(crate) fn format_warning_text(&self) -> Option<String> {
        let mut warnings = Vec::new();
        if self.line_endings == LineEndingStyle::Mixed {
            warnings.push("Mixed line endings detected".to_owned());
        }
        if self.has_decoding_warnings {
            warnings.push("Decoding substitutions present".to_owned());
        }

        if warnings.is_empty() {
            None
        } else {
            Some(warnings.join("; "))
        }
    }

    #[must_use]
    pub(crate) fn preferred_line_ending_style(&self) -> LineEndingStyle {
        match self.preferred_line_ending {
            LineEndingStyle::Lf | LineEndingStyle::Crlf | LineEndingStyle::Cr => {
                self.preferred_line_ending
            }
            LineEndingStyle::Mixed | LineEndingStyle::None => {
                resolve_preferred_line_ending(self.line_endings, self.line_ending_counts)
            }
        }
    }

    /// Whether the encoding can hold any text, so that no text needs to be
    /// looked at: the encodings that are written through UTF-8, which are the
    /// Unicode ones.
    #[must_use]
    pub(crate) fn represents_all_text(&self) -> bool {
        self.encoding().is_some_and(holds_any_text)
    }

    fn encoding(&self) -> Option<&'static Encoding> {
        Encoding::for_label(self.encoding_name.as_bytes())
    }

    #[must_use]
    pub(crate) fn has_non_compliant_characters(&self, text: &str) -> bool {
        self.encoding()
            .is_none_or(|encoding| !holds_any_text(encoding) && encoding.encode(text).2)
    }

    fn apply_inspection(&mut self, inspection: &TextInspection) {
        self.line_ending_counts = inspection.line_ending_counts;
        self.line_endings = inspection.line_endings;
        self.is_ascii_subset = inspection.is_ascii_subset;
    }

    fn from_inspection(
        inspection: TextInspection,
        encoding_name: String,
        has_bom: bool,
        encoding_source: EncodingSource,
        has_decoding_warnings: bool,
    ) -> Self {
        Self {
            encoding_name,
            has_bom,
            line_endings: inspection.line_endings,
            line_ending_counts: inspection.line_ending_counts,
            preferred_line_ending: resolve_preferred_line_ending(
                inspection.line_endings,
                inspection.line_ending_counts,
            ),
            encoding_source,
            is_ascii_subset: inspection.is_ascii_subset,
            has_decoding_warnings,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextArtifactSummary {
    pub(crate) has_ansi_sequences: bool,
    pub(crate) has_carriage_returns: bool,
    pub(crate) has_backspaces: bool,
    pub(crate) has_unicode_format_controls: bool,
    pub(crate) other_control_count: usize,
    pub(crate) ansi_sequence_count: Option<usize>,
    pub(crate) backspace_count: Option<usize>,
    pub(crate) unicode_format_control_count: Option<usize>,
    pub(crate) other_control_count_exact: Option<usize>,
}

impl Default for TextArtifactSummary {
    fn default() -> Self {
        Self {
            has_ansi_sequences: false,
            has_carriage_returns: false,
            has_backspaces: false,
            has_unicode_format_controls: false,
            other_control_count: 0,
            ansi_sequence_count: Some(0),
            backspace_count: Some(0),
            unicode_format_control_count: Some(0),
            other_control_count_exact: Some(0),
        }
    }
}

impl TextArtifactSummary {
    #[must_use]
    pub(crate) fn from_text(text: &str) -> Self {
        TextInspection::inspect(text).artifact_summary
    }

    #[must_use]
    pub(crate) fn has_control_chars(&self) -> bool {
        self.has_ansi_sequences
            || self.has_carriage_returns
            || self.has_backspaces
            || self.has_unicode_format_controls
            || self.other_control_count > 0
    }

    #[must_use]
    pub(crate) fn status_text(&self) -> Option<String> {
        if !self.has_control_chars() {
            return None;
        }

        let mut parts = Vec::new();

        if self.has_ansi_sequences {
            parts.push("ANSI");
        }
        if self.has_carriage_returns {
            parts.push("CR");
        }
        if self.has_backspaces {
            parts.push("BS");
        }
        if self.has_unicode_format_controls {
            parts.push("Unicode controls");
        }
        if self.other_control_count > 0 {
            parts.push("CTL");
        }

        Some(format!("Control characters detected: {}", parts.join(", ")))
    }

    pub(crate) fn mark_ansi_sequence(&mut self) {
        self.has_ansi_sequences = true;
        self.ansi_sequence_count = self
            .ansi_sequence_count
            .and_then(|count| count.checked_add(1));
    }

    pub(crate) fn mark_backspace(&mut self) {
        self.has_backspaces = true;
        self.backspace_count = self.backspace_count.and_then(|count| count.checked_add(1));
    }

    pub(crate) fn mark_unicode_format_control(&mut self) {
        self.has_unicode_format_controls = true;
        self.unicode_format_control_count = self
            .unicode_format_control_count
            .and_then(|count| count.checked_add(1));
    }

    pub(crate) fn mark_other_control(&mut self) {
        self.other_control_count = self.other_control_count.saturating_add(1);
        self.other_control_count_exact = self
            .other_control_count_exact
            .and_then(|count| count.checked_add(1));
    }

    pub(crate) fn has_uncertain_non_line_ending_evidence(&self) -> bool {
        self.ansi_sequence_count.is_none()
            || self.backspace_count.is_none()
            || self.unicode_format_control_count.is_none()
            || self.other_control_count_exact.is_none()
    }

    pub(crate) fn apply_non_line_ending_evidence_delta(&mut self, deleted: &Self, inserted: &Self) {
        let has_ansi_sequences =
            self.has_ansi_sequences || deleted.has_ansi_sequences || inserted.has_ansi_sequences;
        let has_backspaces =
            self.has_backspaces || deleted.has_backspaces || inserted.has_backspaces;
        let has_unicode_format_controls = self.has_unicode_format_controls
            || deleted.has_unicode_format_controls
            || inserted.has_unicode_format_controls;
        let other_control_count = self
            .other_control_count
            .max(deleted.other_control_count)
            .max(inserted.other_control_count);
        self.ansi_sequence_count = apply_evidence_count_delta(
            self.ansi_sequence_count,
            deleted.ansi_sequence_count,
            inserted.ansi_sequence_count,
        );
        self.backspace_count = apply_evidence_count_delta(
            self.backspace_count,
            deleted.backspace_count,
            inserted.backspace_count,
        );
        self.unicode_format_control_count = apply_evidence_count_delta(
            self.unicode_format_control_count,
            deleted.unicode_format_control_count,
            inserted.unicode_format_control_count,
        );
        self.other_control_count_exact = apply_evidence_count_delta(
            self.other_control_count_exact,
            deleted.other_control_count_exact,
            inserted.other_control_count_exact,
        );
        self.has_ansi_sequences =
            evidence_count_has_control(self.ansi_sequence_count, has_ansi_sequences);
        self.has_backspaces = evidence_count_has_control(self.backspace_count, has_backspaces);
        self.has_unicode_format_controls = evidence_count_has_control(
            self.unicode_format_control_count,
            has_unicode_format_controls,
        );
        self.other_control_count = self
            .other_control_count_exact
            .unwrap_or_else(|| usize::from(other_control_count > 0));
    }
}

fn apply_evidence_count_delta(
    current: Option<usize>,
    deleted: Option<usize>,
    inserted: Option<usize>,
) -> Option<usize> {
    match (current, deleted, inserted) {
        (Some(current), Some(deleted), Some(inserted)) => {
            current.checked_sub(deleted)?.checked_add(inserted)
        }
        _ => None,
    }
}

fn evidence_count_has_control(count: Option<usize>, previous: bool) -> bool {
    count.map_or(previous, |count| count > 0)
}
