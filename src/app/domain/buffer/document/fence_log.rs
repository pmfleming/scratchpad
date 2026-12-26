//! The edits a document records for its Markdown fence index.
//!
//! A document with Markdown on carries a [`FenceEditLog`]. Every text
//! mutation of the document records one [`FenceEdit`] right after it, while
//! the piece tree is exactly as that edit left it, which is what
//! [`FenceEdit::after_edit`] needs to classify the edited lines. The app
//! drains the log into the index ([`TextDocument::take_fence_edits`]) before
//! the index is read or scanned.
//!
//! The log lives in the document's content state, so it is cloned and
//! restored together with the text: a history replay that fails and rolls the
//! text back rolls the log back too.
//!
//! Safety net: the log remembers the identity of the tree as of its last
//! record. A text change that skipped the log (a future edit path, a tree
//! replaced wholesale) leaves the identity different, and the drain then
//! answers "rescan everything" instead of a wrong delta. Every logged
//! mutation compares the identity before it changes the text
//! ([`TextDocument::fence_log_before_edit`]), so a logged edit cannot hide
//! an unlogged change made before it.
//!
//! The owner of the index visits a document only when it has something
//! to catch up with: the log reports its first edit after each drain, and
//! its own end, through a [`FenceLogSignal`] (see the app's
//! `maintain_markdown_fence_indexes`).
//!
//! A document with Markdown off has no log; each mutation then costs one
//! `Option` check.
use super::TextDocument;
use super::edit_logs::EditLogs;
use crate::app::domain::markdown::FenceEdit;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Weak};

/// Edits kept one by one between drains; later edits are summarised by the
/// first char offset they touched (see [`FenceEditLog::overflow_from`]).
/// An edit that keeps the line count applies to the index in O(log n), so
/// up to this many are kept: enough for one row or column command on a grid
/// table, which edits every row, or runs of rows of a long one, in one
/// operation.
const LOGGED_EDITS: usize = 256;
/// Of the kept edits, those that change the line count: each shifts every
/// later index entry when applied. Enough for a column command on a table of
/// a megabyte.
const LOGGED_SHIFTING_EDITS: usize = 64;

static NEXT_LOG_TOKEN: AtomicU64 = AtomicU64::new(1);

/// The token of a log that missed a change: never handed out, so the next
/// drain resets.
const BROKEN: u64 = 0;

fn next_token() -> u64 {
    NEXT_LOG_TOKEN.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Debug)]
pub(crate) struct FenceEditLog {
    /// Names the text the index was last brought up to date with. Clones of
    /// a document share it until one of them is drained.
    token: u64,
    /// The tree's identity right after the last recorded edit.
    tree: Weak<()>,
    edits: Vec<FenceEdit>,
    /// How many of `edits` change the line count.
    shifting: usize,
    /// Once the log is full (see [`LOGGED_EDITS`]): the smallest char offset
    /// any later edit touched.
    /// Text before it is unchanged by those edits, so they are applied as a
    /// rescan from its line.
    overflow_from: Option<usize>,
    /// Reports edits and the log's end to the index's owner, if it
    /// watches.
    signal: Option<Arc<FenceLogSignal>>,
}

/// Where a document's edit log reports to the owner of its index: the
/// document's buffer and a channel the owner drains once per frame.
#[derive(Clone, Debug)]
pub(crate) struct FenceLogWatch {
    pub(crate) buffer_id: u64,
    pub(crate) notices: Sender<u64>,
}

/// Shared by a log and the copies of its document. Sends the buffer's id
/// to its watch when the document gets edits to drain (once until the next
/// drain) and when the last copy of the log is dropped (the document closed
/// or was replaced, or Markdown was switched off), so the owner visits only
/// the documents that need it.
#[derive(Debug)]
pub(crate) struct FenceLogSignal {
    watch: FenceLogWatch,
    pending: AtomicBool,
}

impl FenceLogSignal {
    fn new(watch: &FenceLogWatch) -> Arc<Self> {
        Arc::new(Self {
            watch: watch.clone(),
            pending: AtomicBool::new(false),
        })
    }

    fn note_edit(&self) {
        if !self.pending.swap(true, Ordering::AcqRel) {
            let _ = self.watch.notices.send(self.watch.buffer_id);
        }
    }

    fn drained(&self) {
        self.pending.store(false, Ordering::Release);
    }
}

impl Drop for FenceLogSignal {
    fn drop(&mut self) {
        let _ = self.watch.notices.send(self.watch.buffer_id);
    }
}

/// What the index must apply to catch up with the document.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FenceEditsTaken {
    /// The index is current.
    Current,
    /// Apply these edits, in order.
    Edits(Vec<FenceEdit>),
    /// The document cannot be related to what the index describes (no log, a
    /// different log, or a change the log missed): rescan from the top.
    Reset,
}

impl FenceEditsTaken {
    /// The edits to apply, a reset being a rescan from line 0.
    #[must_use]
    pub(crate) fn into_edits(self) -> Vec<FenceEdit> {
        match self {
            Self::Current => Vec::new(),
            Self::Edits(edits) => edits,
            Self::Reset => vec![FenceEdit::rescan_from(0)],
        }
    }
}

impl TextDocument {
    /// Starts (or restarts) recording edits for a fence index that describes
    /// the document as it is now. Returns the token to drain with.
    #[cfg(test)]
    pub(crate) fn start_fence_edit_log(&mut self) -> u64 {
        self.start_fence_edit_log_watched(None)
    }

    /// [`Self::start_fence_edit_log`], reporting to `watch` (see
    /// [`FenceLogSignal`]).
    pub(crate) fn start_fence_edit_log_watched(&mut self, watch: Option<&FenceLogWatch>) -> u64 {
        let signal = watch.map(FenceLogSignal::new);
        self.restart_fence_edit_log(signal)
    }

    fn restart_fence_edit_log(&mut self, signal: Option<Arc<FenceLogSignal>>) -> u64 {
        let token = next_token();
        let tree = self.content.piece_tree.snapshot_identity();
        EditLogs::start(&mut self.content.logs).fence = Some(FenceEditLog {
            token,
            tree,
            edits: Vec::new(),
            shifting: 0,
            overflow_from: None,
            signal,
        });
        token
    }

    /// Stops recording (Markdown switched off).
    pub(crate) fn stop_fence_edit_log(&mut self) {
        EditLogs::stop(&mut self.content.logs, |logs| logs.fence = None);
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn has_fence_edit_log(&self) -> bool {
        EditLogs::fence(self.content.logs.as_deref()).is_some()
    }

    /// The edits since the index last caught up (`token`), and the token to
    /// use next time. Reads at most one line index; O(1) when nothing changed.
    /// A log started again (a reset) keeps reporting to the same watch, or
    /// to `watch` if the document had no log.
    pub(crate) fn take_fence_edits(
        &mut self,
        token: u64,
        watch: Option<&FenceLogWatch>,
    ) -> (FenceEditsTaken, u64) {
        let identity = self.content.piece_tree.snapshot_identity();
        let Some(log) = EditLogs::fence_mut(&mut self.content.logs) else {
            let signal = watch.map(FenceLogSignal::new);
            return (FenceEditsTaken::Reset, self.restart_fence_edit_log(signal));
        };
        if let Some(signal) = &log.signal {
            signal.drained();
        }
        let continuous = log.token == token && Weak::ptr_eq(&log.tree, &identity);
        if !continuous {
            let signal = log.signal.take();
            return (FenceEditsTaken::Reset, self.restart_fence_edit_log(signal));
        }
        if log.edits.is_empty() && log.overflow_from.is_none() {
            return (FenceEditsTaken::Current, token);
        }
        let mut edits = std::mem::take(&mut log.edits);
        log.shifting = 0;
        if let Some(offset) = log.overflow_from.take() {
            let line = self
                .content
                .piece_tree
                .resident_line_index_at_offset(offset)
                .unwrap_or(0);
            edits.push(FenceEdit::rescan_from(line));
        }
        let token = next_token();
        log.token = token;
        (FenceEditsTaken::Edits(edits), token)
    }

    /// Called before a logged mutation changes the text. If the text changed
    /// since the last record without being logged, the log can no longer
    /// describe the document: it is marked so the next drain resets, and
    /// records nothing more until then. Returns whether there is a log.
    /// O(1); with Markdown off, one `Option` check.
    pub(super) fn fence_log_before_edit(&mut self) -> bool {
        let content = &mut self.content;
        let Some(log) = EditLogs::fence_mut(&mut content.logs) else {
            return false;
        };
        if let Some(signal) = &log.signal {
            signal.note_edit();
        }
        if log.token != BROKEN && !content.piece_tree.has_snapshot_identity(&log.tree) {
            log.token = BROKEN;
            log.edits = Vec::new();
            log.shifting = 0;
            log.overflow_from = None;
        }
        true
    }

    /// Line breaks in `range`, counted before it is removed, for the log, from
    /// text in memory only (see `FenceEdit`). `None` when there is no log.
    /// Call it before the mutation ([`Self::fence_log_before_edit`]).
    pub(super) fn fence_removed_breaks(&mut self, range: &Range<usize>) -> Option<RemovedBreaks> {
        if !self.fence_log_before_edit() {
            return None;
        }
        let log = EditLogs::fence(self.content.logs.as_deref())?;
        if log.token == BROKEN {
            return Some(RemovedBreaks::Unknown);
        }
        if log.overflow_from.is_some() || log.edits.len() >= LOGGED_EDITS {
            return Some(RemovedBreaks::Unknown);
        }
        let tree = &self.content.piece_tree;
        let start = tree.resident_line_index_at_offset(range.start);
        let end = tree.resident_line_index_at_offset(range.end);
        Some(
            start
                .zip(end)
                .and_then(|(start, end)| end.checked_sub(start))
                .map_or(RemovedBreaks::Unknown, RemovedBreaks::Counted),
        )
    }

    /// Records a replacement right after it was made: `removed_breaks` from
    /// [`Self::fence_removed_breaks`], and `inserted` the text now at
    /// `start_char` (or only its char count, when it is not at hand).
    pub(super) fn record_fence_edit(
        &mut self,
        start_char: usize,
        removed_breaks: RemovedBreaks,
        inserted: FenceInserted<'_>,
    ) {
        let content = &mut self.content;
        let Some(log) = EditLogs::fence_mut(&mut content.logs).filter(|log| log.token != BROKEN)
        else {
            return;
        };
        let tree = &content.piece_tree;
        log.tree = tree.snapshot_identity();
        if log.overflow_from.is_some() || log.edits.len() >= LOGGED_EDITS {
            log.overflow_from = Some(
                log.overflow_from
                    .map_or(start_char, |at| at.min(start_char)),
            );
            return;
        }
        let edit = match (inserted, removed_breaks) {
            (FenceInserted::Text(text), RemovedBreaks::Counted(removed)) => {
                FenceEdit::after_lines_change(tree, start_char, removed, text)
            }
            (FenceInserted::Chars(chars), RemovedBreaks::Counted(removed)) => {
                FenceEdit::after_change(tree, start_char, Some(removed), chars)
            }
            (_, RemovedBreaks::Unknown) => FenceEdit::after_change(tree, start_char, None, 0),
        };
        if edit.moves_lines() {
            if log.shifting >= LOGGED_SHIFTING_EDITS {
                log.overflow_from = Some(start_char);
                return;
            }
            log.shifting += 1;
        }
        log.edits.push(edit);
    }

    /// Records a change the log cannot describe precisely: everything from
    /// `start_char` on is rescanned.
    pub(super) fn record_fence_rescan_from(&mut self, start_char: usize) {
        let content = &mut self.content;
        let Some(log) = EditLogs::fence_mut(&mut content.logs).filter(|log| log.token != BROKEN)
        else {
            return;
        };
        if let Some(signal) = &log.signal {
            signal.note_edit();
        }
        log.tree = content.piece_tree.snapshot_identity();
        if start_char == 0 {
            // Everything is rescanned: the edits before do not matter.
            log.edits.clear();
            log.shifting = 0;
        }
        log.overflow_from = Some(
            log.overflow_from
                .map_or(start_char, |at| at.min(start_char)),
        );
    }
}

/// Line breaks an edit removed, counted before it.
#[derive(Clone, Copy)]
pub(super) enum RemovedBreaks {
    Counted(usize),
    /// Not counted (a failed read, or the log is past its per-edit limit).
    Unknown,
}

/// The inserted text of a recorded edit.
#[derive(Clone, Copy)]
pub(super) enum FenceInserted<'a> {
    Text(&'a str),
    Chars(usize),
}
