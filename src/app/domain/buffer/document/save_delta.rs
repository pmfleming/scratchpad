//! The lines of a document that differ from its file on disk as the tab last
//! synchronised with it, kept up to date by its edits.
//!
//! A document whose changes are shown carries a [`SaveDelta`] in its content
//! state, beside the fence log, so it is cloned and rolled back with the
//! text. Each mutation reports its first line, the line breaks it removed
//! (counted before it) and the line breaks it inserted (two line lookups
//! after it, never a read of the inserted text), and the delta marks the
//! lines it touched. It may mark too much (undoing one of several edits
//! leaves its line marked; a bulk replacement marks the lines from its first
//! range to its last), never too little: an exact comparison with the disk
//! file (`line_diff`, off the UI thread) replaces the runs when it can.
//!
//! As with the fence log, the delta remembers the tree's identity after its
//! last record. A change that reached the tree by another path makes the
//! delta unknown: it shows nothing until a comparison replaces it, rather
//! than marks on the wrong lines. A line lookup that would need text not in
//! memory does the same.
//!
//! Without a delta (the setting off, a buffer never saved), each mutation
//! costs one `Option` check.
use super::TextDocument;
use super::fence_log::{FenceInserted, RemovedBreaks};
use crate::app::domain::buffer::PieceTreeLite;
use std::ops::Range;
use std::sync::Weak;

/// Most runs kept: past it, the two nearest merge.
const MAX_RUNS: usize = 1024;

/// Lines `start..start + len` differ from the disk file; with `len` 0, lines
/// of the disk file were deleted just before line `start`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LineRun {
    pub(crate) start: usize,
    pub(crate) len: usize,
}

impl LineRun {
    fn end(self) -> usize {
        self.start + self.len
    }
}

#[derive(Clone, Debug)]
pub(crate) struct SaveDelta {
    /// Sorted and disjoint.
    runs: Vec<LineRun>,
    /// A change was not placed: the runs say nothing until replaced.
    unknown: bool,
    /// The runs may mark more than differs (an undo, a bulk edit, lines
    /// split or joined, a save that raced an edit): a comparison with the
    /// disk file is wanted.
    inexact: bool,
    /// The tree's identity right after the last record.
    tree: Weak<()>,
}

impl SaveDelta {
    /// Lines `at..at + old` were replaced by lines `at..at + new`: the new
    /// lines are marked (with none, the boundary at `at`), together with any
    /// run they touch, and later runs move.
    fn apply(&mut self, at: usize, old: usize, new: usize) {
        let old_end = at + old;
        let first = self.runs.partition_point(|run| run.end() < at);
        let last = first + self.runs[first..].partition_point(|run| run.start <= old_end);
        let touched = &self.runs[first..last];
        let start = touched.first().map_or(at, |run| run.start.min(at));
        let end = touched.last().map_or(old_end, |run| run.end().max(old_end));
        let merged = LineRun {
            start,
            len: end + new - old - start,
        };
        self.runs.splice(first..last, [merged]);
        for run in &mut self.runs[first + 1..] {
            run.start = run.start + new - old;
        }
        if self.runs.len() > MAX_RUNS {
            self.merge_nearest();
        }
    }

    /// Merges the two runs with the fewest lines between them.
    fn merge_nearest(&mut self) {
        let Some(index) = (0..self.runs.len() - 1)
            .min_by_key(|&index| self.runs[index + 1].start - self.runs[index].end())
        else {
            return;
        };
        let next = self.runs.remove(index + 1);
        let run = &mut self.runs[index];
        run.len = next.end() - run.start;
    }

    fn forget(&mut self) {
        self.unknown = true;
        self.runs.clear();
    }
}

/// An edit's lines, taken before it changes the text.
#[derive(Clone, Copy)]
pub(super) struct LineProbe {
    first: usize,
    /// Line breaks the edit removes.
    removed: usize,
    /// The edit removes text.
    removes: bool,
    /// It removes whole lines: it starts at a line's start and the removed
    /// text ends with a line break.
    head: bool,
    /// It removes only line breaks and the lines between them: it starts
    /// at a line's end and ends at one.
    tail: bool,
    /// A bulk edit: all its lines marked.
    bulk: bool,
}

/// The line holding `at`, from text in memory only.
fn line(tree: &PieceTreeLite, at: usize) -> Option<usize> {
    #[cfg(test)]
    tests::LOOKUPS.set(tests::LOOKUPS.get() + 1);
    tree.resident_line_index_at_offset(at)
}

/// Whether `at`, on `line`, is where that line starts.
fn starts_line(tree: &PieceTreeLite, at: usize, line_of_at: usize) -> bool {
    at == 0 || line(tree, at - 1).is_some_and(|before| before < line_of_at)
}

/// Whether `at` is where a line's text ends: a line break (LF or CRLF), from
/// text in memory only, or the end of the text.
fn ends_line(tree: &PieceTreeLite, at: usize) -> bool {
    let len = tree.len_chars();
    if at >= len {
        return true;
    }
    let mut head = [0_u8; 2];
    let mut read = 0;
    for span in tree.resident_spans(at..(at + 2).min(len)) {
        let Some(span) = span else {
            return false;
        };
        for byte in span.text.bytes().take(2 - read) {
            head[read] = byte;
            read += 1;
        }
    }
    matches!(&head[..read], [b'\n', ..] | [b'\r', b'\n'])
}

impl LineProbe {
    /// The probe of an edit of `range`; with `whole` false, a bulk edit whose
    /// lines are all marked (no look at its ends).
    fn new(tree: &PieceTreeLite, range: &Range<usize>, whole: bool) -> Option<Self> {
        let first = line(tree, range.start)?;
        let removes = range.end > range.start;
        let removed = if removes {
            line(tree, range.end)? - first
        } else {
            0
        };
        let edges = whole && removed > 0;
        let last = first + removed;
        Some(Self {
            first,
            removed,
            removes,
            head: edges
                && starts_line(tree, range.start, first)
                && starts_line(tree, range.end, last),
            tail: edges && ends_line(tree, range.start) && ends_line(tree, range.end),
            bulk: !whole,
        })
    }

    /// The lines the edit replaced, once `chars` chars were inserted at
    /// `start`: lines `at..at + old` became lines `at..at + new`.
    fn replaced(self, tree: &PieceTreeLite, start: usize, chars: usize) -> Option<[usize; 3]> {
        let Self { first, removed, .. } = self;
        let inserted = if chars > 0 {
            line(tree, start + chars)? - first
        } else {
            0
        };
        if removed == 0 && inserted == 0 {
            return Some([first, 1, 1]);
        }
        Some(match self.edges(tree, start, chars, first + inserted) {
            (true, _) => [first, removed, inserted],
            (false, true) => [first + 1, removed, inserted],
            (false, false) => [first, removed + 1, inserted + 1],
        })
    }

    /// Whether the edit, now that `chars` chars ending on line `last` are at
    /// `start`, left the line before it whole (`head`: it replaced whole
    /// lines) or the line it started on (`tail`: it replaced only what
    /// followed that line's text).
    fn edges(self, tree: &PieceTreeLite, start: usize, chars: usize, last: usize) -> (bool, bool) {
        // The inserted text is empty or ends with a line break; starts with one.
        let ends_with_break = || chars == 0 || starts_line(tree, start + chars, last);
        let starts_with_break = || chars == 0 || ends_line(tree, start);
        if self.removes {
            (
                self.head && ends_with_break(),
                self.tail && starts_with_break(),
            )
        } else {
            (
                starts_line(tree, start, self.first) && ends_with_break(),
                ends_line(tree, start + chars) && starts_with_break(),
            )
        }
    }
}

impl TextDocument {
    /// Starts tracking the lines that differ from the disk file, which the
    /// text equals (`known`) or may not (then unknown until compared).
    pub(crate) fn start_save_delta(&mut self, known: bool) {
        self.content.save_delta = Some(Box::new(SaveDelta {
            runs: Vec::new(),
            unknown: !known,
            inexact: false,
            tree: self.content.piece_tree.snapshot_identity(),
        }));
    }

    /// Stops tracking.
    pub(crate) fn stop_save_delta(&mut self) {
        self.content.save_delta = None;
    }

    /// The text equals the disk file now (saved, or found equal).
    pub(crate) fn clear_save_delta(&mut self) {
        self.set_save_delta_runs(Vec::new());
    }

    /// The lines that differ from the disk file are `runs`, exactly.
    pub(crate) fn set_save_delta_runs(&mut self, runs: Vec<LineRun>) {
        let identity = self.content.piece_tree.snapshot_identity();
        if let Some(delta) = self.content.save_delta.as_deref_mut() {
            *delta = SaveDelta {
                runs,
                unknown: false,
                inexact: false,
                tree: identity,
            };
        }
    }

    /// Whether the lines that differ from the disk file are tracked.
    #[must_use]
    pub(crate) fn has_save_delta(&self) -> bool {
        self.content.save_delta.is_some()
    }

    /// The runs of lines that differ from the disk file, unless they are not
    /// known (tracking off, a change not placed, or the text changed by a
    /// path that did not report it). O(1).
    #[must_use]
    pub(crate) fn save_delta_runs(&self) -> Option<&[LineRun]> {
        let delta = self.content.save_delta.as_deref()?;
        (!delta.unknown && self.content.piece_tree.has_snapshot_identity(&delta.tree))
            .then_some(delta.runs.as_slice())
    }

    /// Tracked, but not known: a comparison with the disk file is needed.
    #[must_use]
    pub(crate) fn save_delta_is_unknown(&self) -> bool {
        self.has_save_delta() && self.save_delta_runs().is_none()
    }

    /// Tracked, and not known or perhaps marking more than differs: a
    /// comparison with the disk file is wanted.
    #[must_use]
    pub(crate) fn save_delta_wants_comparison(&self) -> bool {
        self.content
            .save_delta
            .as_deref()
            .is_some_and(|delta| delta.inexact)
            || self.save_delta_is_unknown()
    }

    /// The runs may mark more than differs (an undo or redo replayed an
    /// edit): a comparison is wanted.
    pub(crate) fn want_save_delta_comparison(&mut self) {
        if let Some(delta) = self.content.save_delta.as_deref_mut() {
            delta.inexact = true;
        }
    }

    /// Before a mutation of `range`: what both edit logs need.
    pub(super) fn before_edit(&mut self, range: &Range<usize>) -> EditProbe {
        let fence = if range.is_empty() {
            self.fence_log_before_edit()
                .then_some(RemovedBreaks::Counted(0))
        } else {
            self.fence_removed_breaks(range)
        };
        EditProbe {
            fence,
            lines: self.save_delta_probe(range, true),
        }
    }

    /// After the mutation `probe` was taken for: `inserted` (`chars` chars)
    /// is now at `start`.
    pub(super) fn after_edit(
        &mut self,
        probe: EditProbe,
        start: usize,
        inserted: FenceInserted<'_>,
        chars: usize,
    ) {
        if let Some(removed) = probe.fence {
            self.record_fence_edit(start, removed, inserted);
        }
        if let Some(lines) = probe.lines {
            self.record_save_delta(lines, start, chars);
        }
    }

    /// The probe of an edit of `range` (see [`LineProbe::new`]), or `None`
    /// when nothing is tracked; a change not reported since the last record,
    /// or a line not in memory, makes the delta unknown.
    pub(super) fn save_delta_probe(
        &mut self,
        range: &Range<usize>,
        whole: bool,
    ) -> Option<LineProbe> {
        let content = &mut self.content;
        let delta = content.save_delta.as_deref_mut()?;
        if delta.unknown {
            return None;
        }
        let tree = &content.piece_tree;
        let probe = tree
            .has_snapshot_identity(&delta.tree)
            .then(|| LineProbe::new(tree, range, whole))
            .flatten();
        if probe.is_none() {
            delta.forget();
        }
        probe
    }

    /// Records the edit `probe` was taken for, now that `chars` chars are at
    /// `start`.
    pub(super) fn record_save_delta(&mut self, probe: LineProbe, start: usize, chars: usize) {
        let content = &mut self.content;
        let Some(delta) = content.save_delta.as_deref_mut() else {
            return;
        };
        let tree = &content.piece_tree;
        match probe.replaced(tree, start, chars) {
            // Lines split or joined (an Enter, a paste of lines) may leave
            // a line marked that is the disk file's again, or a deletion
            // merged into the lines beside it: a comparison is wanted.
            Some([at, old, new]) => {
                delta.apply(at, old, new);
                delta.inexact |= probe.bulk || old != new;
            }
            None => delta.forget(),
        }
        delta.tree = tree.snapshot_identity();
    }
}

/// What an edit is for the document's two logs, taken before it.
pub(super) struct EditProbe {
    fence: Option<RemovedBreaks>,
    lines: Option<LineProbe>,
}

#[cfg(test)]
#[path = "save_delta_tests.rs"]
mod tests;
