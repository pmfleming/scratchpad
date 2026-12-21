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
use super::fence_line::{ALL_HTML_ENDS, LineClass};
use crate::app::capacity_metrics;
use crate::app::domain::buffer::PieceTreeLite;
use std::ops::ControlFlow;

/// Most chars read on each side of an edit to find the ends of the edited
/// lines (about one chunk of text at most).
pub(crate) const EDIT_LINE_PROBE_CHARS: usize = 4096;

/// Most inserted bytes classified on the UI thread; a larger insertion is
/// rescanned in the background.
pub(crate) const EDIT_INSERTED_BYTES: usize = 64 * 1024;

/// One replacement, as applied to the document.
#[derive(Clone, Copy, Debug)]
pub(crate) struct EditedSpan<'a> {
    /// Char offset where text was removed and inserted.
    pub(crate) start_char: usize,
    /// The removed text, or `None` when it is not in memory (a large edit
    /// recorded by reference).
    pub(crate) removed_text: Option<&'a str>,
    /// The inserted text exactly as it is now in the document (after line
    /// ending normalisation).
    pub(crate) inserted_text: &'a str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FenceEdit {
    /// Lines `first_line ..= first_line + removed_breaks` of the old document
    /// were replaced by `new_lines.len()` lines (at least one), classified.
    Lines {
        first_line: usize,
        removed_breaks: usize,
        new_lines: Vec<LineClass>,
        /// The line before them, if it lies whole within the probe (`None`
        /// for the first line).
        previous: Option<LineClass>,
        /// The line after them, or its start, as far as the probe read it.
        next_line: Option<NextLine>,
    },
    /// Everything from `first_line` on must be rescanned.
    Rescan { first_line: usize },
}

/// The line after the edited ones, as the probe read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NextLine {
    /// The whole line.
    Whole(LineClass),
    /// The start of a line that runs past the probe, which decided its class
    /// (see [`FenceLineScanner::decided`]); it may still hold a lone CR.
    Start(LineClass),
}

impl FenceEdit {
    #[must_use]
    pub(crate) fn rescan_from(first_line: usize) -> Self {
        Self::Rescan { first_line }
    }

    /// Whether the edit changes the line count, so that applying it moves
    /// every later line of the index.
    #[must_use]
    pub(crate) fn moves_lines(&self) -> bool {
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
    pub(crate) fn after_edit(tree: &PieceTreeLite, edit: EditedSpan<'_>) -> Self {
        let Some(first_line) = tree.resident_line_index_at_offset(edit.start_char) else {
            return Self::rescan_from(0);
        };
        Self::classify(tree, edit, first_line).unwrap_or(Self::Rescan { first_line })
    }

    /// Describes one operation of several replacements. A single replacement
    /// is described exactly; several are rescanned from the first line any of
    /// them touched (text before the smallest start offset is unchanged).
    #[cfg(test)]
    #[must_use]
    pub(crate) fn after_edits(tree: &PieceTreeLite, edits: &[EditedSpan<'_>]) -> Self {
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
    pub(crate) fn after_change(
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
    pub(crate) fn after_lines_change(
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
        capacity_metrics::record_markdown_read_beyond_slice(prefix.read + suffix.read);
        // An edit has no machine to say which HTML ends matter: every line is
        // read for all of them.
        let mut scanner = FenceLineScanner::wanting(ALL_HTML_ENDS);
        let mut new_lines = Vec::new();
        for text in [prefix.text.as_str(), inserted, suffix.text.as_str()] {
            let _ = scanner.feed(text.as_bytes(), |class| {
                new_lines.push(*class);
                ControlFlow::Continue(ALL_HTML_ENDS)
            });
        }
        new_lines.push(scanner.finish_line());
        capacity_metrics::record_markdown_parse_lines(new_lines.len());
        Some(Self::Lines {
            first_line,
            removed_breaks,
            new_lines,
            previous: prefix.previous,
            next_line: suffix.next_line,
        })
    }
}

/// The start of the first edited line, and what precedes it.
struct Prefix {
    /// From the start of the line up to the edit.
    text: String,
    /// The line before, if it lies whole within the probe (`None` for the
    /// first line).
    previous: Option<LineClass>,
    /// Bytes read.
    read: usize,
}

/// The end of the last edited line, and what follows it.
struct Suffix {
    /// From the end of the edit up to the end of the line, without the `\n`.
    text: String,
    /// The next line, or the start of it that decides its class.
    next_line: Option<NextLine>,
    /// Bytes read.
    read: usize,
}

/// Text from the start of the line containing `offset` up to `offset`.
/// Text before the line's start need not be resident: a span that is not
/// in memory only matters if no line break follows it.
fn line_prefix(tree: &PieceTreeLite, offset: usize) -> Option<Prefix> {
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
    let read = text.len();
    match text.rfind('\n') {
        Some(newline) => {
            let previous = previous_line(&text[..newline], from_document_start);
            Some(Prefix {
                text: text.split_off(newline + 1),
                previous,
                read,
            })
        }
        None if from_document_start => Some(Prefix {
            text,
            previous: None,
            read,
        }),
        None => None,
    }
}

/// The class of the line ending `before` (text up to, not including, its
/// `\n`); `None` if the line may start before it.
fn previous_line(before: &str, from_document_start: bool) -> Option<LineClass> {
    let line = match before.rfind('\n') {
        Some(newline) => &before[newline + 1..],
        None if from_document_start => before,
        None => return None,
    };
    Some(classify(line))
}

/// Text from `offset` up to the end of its line, without the `\n`; read
/// only up to that line break, which must come within the probe. The line
/// after it is classified too: whole when it ends within the probe, else
/// from its start when that decides its class.
fn line_suffix(tree: &PieceTreeLite, offset: usize) -> Option<Suffix> {
    if offset > tree.len_chars() {
        return None;
    }
    let window = offset
        ..offset
            .saturating_add(EDIT_LINE_PROBE_CHARS)
            .min(tree.len_chars());
    let mut text = String::new();
    let mut newlines = 0;
    // Whether `text` runs, all resident, to the window's end.
    let mut whole = true;
    for span in tree.resident_spans(window.clone()) {
        let Some(span) = span else {
            whole = false;
            break;
        };
        text.push_str(&span.text);
        newlines += memchr::memchr_iter(b'\n', span.text.as_bytes()).count();
        if newlines >= 2 {
            whole = false;
            break;
        }
    }
    let at_document_end = whole && window.end == tree.len_chars();
    let read = text.len();
    let Some(newline) = text.find('\n') else {
        // The line runs to the document's end: no line after it.
        return at_document_end.then_some(Suffix {
            text,
            next_line: None,
            read,
        });
    };
    let next = &text[newline + 1..];
    let next_line = match next.find('\n') {
        Some(end) => Some(NextLine::Whole(classify(&next[..end]))),
        None if at_document_end => Some(NextLine::Whole(classify(next))),
        None => decided_start(next).map(NextLine::Start),
    };
    text.truncate(newline);
    Some(Suffix {
        text,
        next_line,
        read,
    })
}

/// The class of one line (without its `\n`), read for every HTML end.
fn classify(line: &str) -> LineClass {
    let mut scanner = FenceLineScanner::wanting(ALL_HTML_ENDS);
    let _ = scanner.feed(line.as_bytes(), |_| ControlFlow::Continue(ALL_HTML_ENDS));
    scanner.finish_line()
}

/// The class of a line that starts with `start`, if that much decides it.
fn decided_start(start: &str) -> Option<LineClass> {
    let mut scanner = FenceLineScanner::default();
    let _ = scanner.feed(start.as_bytes(), |_| ControlFlow::Continue(0));
    scanner.decided()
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
