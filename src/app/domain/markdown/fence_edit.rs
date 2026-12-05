//! An edit, described in lines, for [`FenceIndex::apply_edit`].
//!
//! Whether an edit adds, removes or changes a fence line depends only on the
//! edited lines. [`FenceEdit::after_edit`] classifies them right after the
//! edit, on the UI thread, from the inserted text (held by the caller) and the
//! rest of the first and last edited lines, bounded by
//! [`EDIT_LINE_PROBE_CHARS`] each. Classifying is optional work, done in the
//! middle of an edit: it reads only text that is already in memory
//! (`resident_*` reads), so it never reads the store, waits for it or faults
//! the document. A longer line, text that is not resident, an edit too large
//! to classify cheaply, or removed text that is not in memory gives
//! [`FenceEdit::Rescan`] instead, which reads nothing and lets the background
//! scan settle the lines.
//!
//! [`FenceIndex::apply_edit`]: super::FenceIndex::apply_edit
use super::FenceLineScanner;
use super::fence_line::LineClass;
use crate::app::capacity_metrics;
use crate::app::domain::buffer::PieceTreeLite;
use std::ops::ControlFlow;

/// Most chars read on each side of an edit to find the ends of the edited
/// lines (about one chunk of text at most).
pub const EDIT_LINE_PROBE_CHARS: usize = 4096;

/// Most inserted bytes classified on the UI thread; a larger insertion is
/// rescanned in the background.
pub const EDIT_INSERTED_BYTES: usize = 64 * 1024;

/// One replacement, as applied to the document.
#[derive(Clone, Copy, Debug)]
pub struct EditedSpan<'a> {
    /// Char offset where text was removed and inserted.
    pub start_char: usize,
    /// The removed text, or `None` when it is not in memory (a large edit
    /// recorded by reference).
    pub removed_text: Option<&'a str>,
    /// The inserted text exactly as it is now in the document (after line
    /// ending normalisation).
    pub inserted_text: &'a str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FenceEdit {
    /// Lines `first_line ..= first_line + removed_breaks` of the old document
    /// were replaced by `new_lines.len()` lines (at least one), classified.
    Lines {
        first_line: usize,
        removed_breaks: usize,
        new_lines: Vec<LineClass>,
    },
    /// Everything from `first_line` on must be rescanned.
    Rescan { first_line: usize },
}

impl FenceEdit {
    #[must_use]
    pub fn rescan_from(first_line: usize) -> Self {
        Self::Rescan { first_line }
    }

    /// Whether the edit changes the line count, so that applying it moves
    /// every later line of the index.
    #[must_use]
    pub fn moves_lines(&self) -> bool {
        match self {
            Self::Lines {
                removed_breaks,
                new_lines,
                ..
            } => new_lines.len() != removed_breaks + 1,
            Self::Rescan { .. } => false,
        }
    }

    /// Describes one edit. `tree` is the document right after this edit and
    /// before any other.
    #[must_use]
    pub fn after_edit(tree: &PieceTreeLite, edit: EditedSpan<'_>) -> Self {
        let Some(first_line) = tree.resident_line_index_at_offset(edit.start_char) else {
            return Self::rescan_from(0);
        };
        Self::classify(tree, edit, first_line).unwrap_or(Self::Rescan { first_line })
    }

    /// Describes one operation of several replacements. A single replacement
    /// is described exactly; several are rescanned from the first line any of
    /// them touched (text before the smallest start offset is unchanged).
    #[must_use]
    pub fn after_edits(tree: &PieceTreeLite, edits: &[EditedSpan<'_>]) -> Self {
        if let [edit] = edits {
            return Self::after_edit(tree, *edit);
        }
        let start = edits.iter().map(|edit| edit.start_char).min().unwrap_or(0);
        Self::rescan_from(tree.resident_line_index_at_offset(start).unwrap_or(0))
    }

    fn classify(tree: &PieceTreeLite, edit: EditedSpan<'_>, first_line: usize) -> Option<Self> {
        let removed_breaks = edit
            .removed_text?
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count();
        Self::classify_lines(
            tree,
            edit.start_char,
            removed_breaks,
            edit.inserted_text,
            first_line,
        )
    }

    /// Describes one replacement from what the document holds right after
    /// it: `removed_breaks` line breaks were removed at `start_char` (counted
    /// before the edit, `None` if that failed) and `inserted_chars` chars now
    /// follow it. The inserted text is read back from memory; more than
    /// [`EDIT_INSERTED_BYTES`] of it, or text not resident, gives a rescan.
    #[must_use]
    pub fn after_change(
        tree: &PieceTreeLite,
        start_char: usize,
        removed_breaks: Option<usize>,
        inserted_chars: usize,
    ) -> Self {
        let Some(first_line) = tree.resident_line_index_at_offset(start_char) else {
            return Self::rescan_from(0);
        };
        removed_breaks
            .filter(|_| inserted_chars <= EDIT_INSERTED_BYTES)
            .and_then(|removed_breaks| {
                let end = start_char.checked_add(inserted_chars)?;
                let inserted = read(tree, start_char..end)?;
                Self::classify_lines(tree, start_char, removed_breaks, &inserted, first_line)
            })
            .unwrap_or(Self::Rescan { first_line })
    }

    /// Describes one replacement whose inserted text is at hand: `removed_breaks`
    /// line breaks were removed at `start_char` and `inserted` now follows it.
    /// `tree` is the document right after this edit and before any other.
    #[must_use]
    pub fn after_lines_change(
        tree: &PieceTreeLite,
        start_char: usize,
        removed_breaks: usize,
        inserted: &str,
    ) -> Self {
        let Some(first_line) = tree.resident_line_index_at_offset(start_char) else {
            return Self::rescan_from(0);
        };
        Self::classify_lines(tree, start_char, removed_breaks, inserted, first_line)
            .unwrap_or(Self::Rescan { first_line })
    }

    fn classify_lines(
        tree: &PieceTreeLite,
        start_char: usize,
        removed_breaks: usize,
        inserted: &str,
        first_line: usize,
    ) -> Option<Self> {
        if inserted.len() > EDIT_INSERTED_BYTES {
            return None;
        }
        let end = start_char.checked_add(inserted.chars().count())?;
        let prefix = line_prefix(tree, start_char)?;
        let suffix = line_suffix(tree, end)?;
        capacity_metrics::record_markdown_read_beyond_slice(prefix.len() + suffix.len());
        let mut scanner = FenceLineScanner::default();
        let mut new_lines = Vec::new();
        for text in [prefix.as_str(), inserted, suffix.as_str()] {
            let _ = scanner.feed(text.as_bytes(), |class| {
                new_lines.push(class);
                ControlFlow::Continue(())
            });
        }
        new_lines.push(scanner.finish_line());
        capacity_metrics::record_markdown_parse_lines(new_lines.len());
        Some(Self::Lines {
            first_line,
            removed_breaks,
            new_lines,
        })
    }
}

/// Text from the start of the line containing `offset` up to `offset`.
/// Text before the line's start need not be resident: a span that is not
/// in memory only matters if no line break follows it.
fn line_prefix(tree: &PieceTreeLite, offset: usize) -> Option<String> {
    let window = offset.saturating_sub(EDIT_LINE_PROBE_CHARS)..offset;
    // Whether `text` runs unbroken from the start of the document.
    let mut from_document_start = window.start == 0;
    let mut text = String::new();
    for span in tree.resident_spans(window) {
        if let Some(span) = span {
            text.push_str(&span.text);
        } else {
            text.clear();
            from_document_start = false;
        }
    }
    match text.rfind('\n') {
        Some(newline) => Some(text.split_off(newline + 1)),
        None if from_document_start => Some(text),
        None => None,
    }
}

/// Text from `offset` up to the end of its line, without the `\n`; read
/// only up to that line break, which must come within the probe.
fn line_suffix(tree: &PieceTreeLite, offset: usize) -> Option<String> {
    if offset > tree.len_chars() {
        return None;
    }
    let window = offset
        ..offset
            .saturating_add(EDIT_LINE_PROBE_CHARS)
            .min(tree.len_chars());
    let at_document_end = window.end == tree.len_chars();
    let mut text = String::new();
    for span in tree.resident_spans(window) {
        let span = span?;
        if let Some(newline) = span.text.find('\n') {
            text.push_str(span.text.get(..newline)?);
            return Some(text);
        }
        text.push_str(&span.text);
    }
    at_document_end.then_some(text)
}

/// The text of `range` if it is all in memory; reads and faults nothing
/// otherwise.
fn read(tree: &PieceTreeLite, range: std::ops::Range<usize>) -> Option<String> {
    let mut text = String::new();
    for span in tree.resident_spans(range) {
        text.push_str(&span?.text);
    }
    Some(text)
}
