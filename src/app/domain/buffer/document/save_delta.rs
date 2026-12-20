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
use super::edit_logs::EditLogs;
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
    /// Where the last recorded edit ended, and the line there.
    after: Option<(usize, usize)>,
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
        self.after = None;
    }
}

/// An edit's lines, taken before it changes the text.
#[derive(Clone, Copy)]
pub(super) struct LineProbe {
    anchor: Anchor,
    /// Line breaks in the whole text before the edit.
    breaks: usize,
    /// Line breaks the edit removes, counted before it; `None` when they are
    /// counted after it, from the text's total (a pure insertion, or one
    /// char removed).
    removed: Option<usize>,
    /// It removes whole lines: it starts at a line's start and the removed
    /// text ends with a line break.
    head: bool,
    /// It removes only line breaks and the lines between them: it starts
    /// at a line's end and ends at one.
    tail: bool,
    /// A bulk edit: all its lines marked.
    bulk: bool,
}

/// Where an edit's first line is known from.
#[derive(Clone, Copy)]
enum Anchor {
    /// The line it starts on.
    First(usize),
    /// The line its one removed char ends on (the line it starts on, less
    /// the line break it removes, if it is one).
    End(usize),
}

impl Anchor {
    /// The anchor of an edit of `range` (`single`: one char removed):
    /// from `after` (where the last edit ended, and its line) when the edit
    /// starts there or, for one char, ends there; else a lookup.
    fn find(
        tree: &PieceTreeLite,
        range: &Range<usize>,
        single: bool,
        after: Option<(usize, usize)>,
    ) -> Option<Self> {
        let at = |offset| {
            after
                .filter(|(end, _)| *end == offset)
                .map(|(_, line)| line)
        };
        Some(match (at(range.start), at(range.end).filter(|_| single)) {
            (Some(first), _) => Self::First(first),
            (None, Some(end)) => Self::End(end),
            (None, None) => Self::First(line(tree, range.start)?),
        })
    }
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
    breaks_first(&head[..read])
}

/// Whether `text` starts with a line break (LF or CRLF).
fn breaks_first(text: &[u8]) -> bool {
    matches!(text, [b'\n', ..] | [b'\r', b'\n', ..])
}

impl LineProbe {
    /// The probe of an edit of `range`: `pure` when it only removes or only
    /// inserts; with `whole` false, a bulk edit whose lines are all marked.
    /// `after` is where the last edit ended and its line, if the text has
    /// not changed since: typing goes on there, and its line needs no
    /// lookup.
    fn new(
        tree: &PieceTreeLite,
        range: &Range<usize>,
        (whole, pure): (bool, bool),
        after: Option<(usize, usize)>,
    ) -> Option<Self> {
        let single = pure && range.end == range.start + 1;
        let mut probe = Self {
            anchor: Anchor::find(tree, range, single, after)?,
            breaks: tree.metrics().newlines,
            removed: None,
            head: false,
            tail: false,
            bulk: !whole,
        };
        if (pure && range.is_empty()) || single {
            return Some(probe);
        }
        probe.count_removed(tree, range, whole)?;
        Some(probe)
    }

    /// Counts the line breaks the edit of `range` removes, and looks at its
    /// ends (unless a bulk edit, not `whole`), before it changes the text.
    fn count_removed(
        &mut self,
        tree: &PieceTreeLite,
        range: &Range<usize>,
        whole: bool,
    ) -> Option<()> {
        let (Anchor::First(first) | Anchor::End(first)) = self.anchor;
        let removed = line(tree, range.end)? - first;
        let edges = whole && removed > 0;
        self.removed = Some(removed);
        self.head = edges
            && starts_line(tree, range.start, first)
            && starts_line(tree, range.end, first + removed);
        self.tail = edges && ends_line(tree, range.start) && ends_line(tree, range.end);
        Some(())
    }

    /// The line breaks the edit removed and inserted, now that `chars` chars
    /// are in: from the text's total of line breaks before and after.
    fn counts(self, tree: &PieceTreeLite, chars: usize) -> (usize, usize) {
        let after = tree.metrics().newlines;
        match self.removed {
            Some(removed) => (removed, after + removed - self.breaks),
            None if chars == 0 => (self.breaks - after, 0),
            None => (0, after - self.breaks),
        }
    }

    /// The lines the edit replaced, once `inserted` (`chars` chars, its text
    /// when at hand) is at `start`: lines `at..at + old` became lines
    /// `at..at + new`, and the line the edit ends on.
    fn replaced(
        self,
        tree: &PieceTreeLite,
        start: usize,
        inserted: (Option<&str>, usize),
    ) -> [usize; 4] {
        let (text, chars) = inserted;
        let (removed, breaks) = self.counts(tree, chars);
        let first = match self.anchor {
            Anchor::First(first) => first,
            Anchor::End(end) => end - removed,
        };
        if removed == 0 && breaks == 0 {
            return [first, 1, 1, first];
        }
        let edges = Edges {
            tree,
            start,
            chars,
            text,
            first,
            last: first + breaks,
        };
        let [at, old, new] = match self.edges(&edges) {
            (true, _) => [first, removed, breaks],
            (false, true) => [first + 1, removed, breaks],
            (false, false) => [first, removed + 1, breaks + 1],
        };
        [at, old, new, first + breaks]
    }

    /// Whether the edit left the line before it whole (`head`: it replaced
    /// whole lines) or the line it started on (`tail`: it replaced only
    /// what followed that line's text). A line it ends with the end of is
    /// enough: where both hold, the lines are the same either way.
    fn edges(self, edges: &Edges<'_, '_>) -> (bool, bool) {
        if self.removed.is_some() {
            (
                self.head && edges.ends_with_break(),
                self.tail && edges.starts_with_break(),
            )
        } else if edges.chars == 0 {
            // One line break removed: the lines around it are as they were.
            (
                starts_line(edges.tree, edges.start, edges.first),
                ends_line(edges.tree, edges.start),
            )
        } else if ends_line(edges.tree, edges.start + edges.chars) && edges.starts_with_break() {
            (false, true)
        } else {
            (
                starts_line(edges.tree, edges.start, edges.first) && edges.ends_with_break(),
                false,
            )
        }
    }
}

/// The text an edit inserted, and where.
struct Edges<'a, 't> {
    tree: &'a PieceTreeLite,
    start: usize,
    chars: usize,
    text: Option<&'t str>,
    first: usize,
    /// The line the inserted text ends on.
    last: usize,
}

impl Edges<'_, '_> {
    /// The inserted text is empty or starts with a line break.
    fn starts_with_break(&self) -> bool {
        match self.text {
            _ if self.chars == 0 => true,
            Some(text) => breaks_first(text.as_bytes()),
            None => ends_line(self.tree, self.start),
        }
    }

    /// The inserted text is empty or ends with a line break.
    fn ends_with_break(&self) -> bool {
        match self.text {
            _ if self.chars == 0 => true,
            Some(text) => text.ends_with('\n'),
            None => starts_line(self.tree, self.start + self.chars, self.last),
        }
    }
}

impl TextDocument {
    /// Starts tracking the lines that differ from the disk file, which the
    /// text equals (`known`) or may not (then unknown until compared).
    pub(crate) fn start_save_delta(&mut self, known: bool) {
        let tree = self.content.piece_tree.snapshot_identity();
        EditLogs::start(&mut self.content.logs).save = Some(SaveDelta {
            runs: Vec::new(),
            unknown: !known,
            inexact: false,
            tree,
            after: None,
        });
    }

    /// Stops tracking.
    pub(crate) fn stop_save_delta(&mut self) {
        EditLogs::stop(&mut self.content.logs, |logs| logs.save = None);
    }

    /// The text equals the disk file now (saved, or found equal).
    pub(crate) fn clear_save_delta(&mut self) {
        self.set_save_delta_runs(Vec::new());
    }

    /// The lines that differ from the disk file are `runs`, exactly.
    pub(crate) fn set_save_delta_runs(&mut self, runs: Vec<LineRun>) {
        let identity = self.content.piece_tree.snapshot_identity();
        if let Some(delta) = EditLogs::save_mut(&mut self.content.logs) {
            *delta = SaveDelta {
                runs,
                unknown: false,
                inexact: false,
                tree: identity,
                after: None,
            };
        }
    }

    /// Whether the lines that differ from the disk file are tracked.
    #[must_use]
    pub(crate) fn has_save_delta(&self) -> bool {
        EditLogs::save(self.content.logs.as_deref()).is_some()
    }

    /// The runs of lines that differ from the disk file, unless they are not
    /// known (tracking off, a change not placed, or the text changed by a
    /// path that did not report it). O(1).
    #[must_use]
    pub(crate) fn save_delta_runs(&self) -> Option<&[LineRun]> {
        let delta = EditLogs::save(self.content.logs.as_deref())?;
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
        EditLogs::save(self.content.logs.as_deref()).is_some_and(|delta| delta.inexact)
            || self.save_delta_is_unknown()
    }

    /// The runs may mark more than differs (an undo or redo replayed an
    /// edit): a comparison is wanted.
    pub(crate) fn want_save_delta_comparison(&mut self) {
        if let Some(delta) = EditLogs::save_mut(&mut self.content.logs) {
            delta.inexact = true;
        }
    }

    /// Before a mutation of `range`: what both edit logs need.
    pub(super) fn before_edit(&mut self, range: &Range<usize>, pure: bool) -> EditProbe {
        let fence = if range.is_empty() {
            self.fence_log_before_edit()
                .then_some(RemovedBreaks::Counted(0))
        } else {
            self.fence_removed_breaks(range)
        };
        EditProbe {
            fence,
            lines: self.save_delta_probe(range, (true, pure)),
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
            let text = match inserted {
                FenceInserted::Text(text) => Some(text),
                FenceInserted::Chars(_) => None,
            };
            self.record_save_delta(lines, start, (text, chars));
        }
    }

    /// The probe of an edit of `range` (see [`LineProbe::new`]), or `None`
    /// when nothing is tracked; a change not reported since the last record,
    /// or a line not in memory, makes the delta unknown.
    pub(super) fn save_delta_probe(
        &mut self,
        range: &Range<usize>,
        kind: (bool, bool),
    ) -> Option<LineProbe> {
        let content = &mut self.content;
        let delta = EditLogs::save_mut(&mut content.logs)?;
        if delta.unknown {
            return None;
        }
        let tree = &content.piece_tree;
        let probe = tree
            .has_snapshot_identity(&delta.tree)
            .then(|| LineProbe::new(tree, range, kind, delta.after))
            .flatten();
        if probe.is_none() {
            delta.forget();
        }
        probe
    }

    /// Records the edit `probe` was taken for, now that `inserted` (its
    /// text when at hand, and its length in chars) is at `start`.
    pub(super) fn record_save_delta(
        &mut self,
        probe: LineProbe,
        start: usize,
        inserted: (Option<&str>, usize),
    ) {
        let content = &mut self.content;
        let Some(delta) = EditLogs::save_mut(&mut content.logs) else {
            return;
        };
        let tree = &content.piece_tree;
        let [at, old, new, last] = probe.replaced(tree, start, inserted);
        delta.apply(at, old, new);
        // Lines split or joined (an Enter, a paste of lines) may leave a
        // line marked that is the disk file's again, or a deletion merged
        // into the lines beside it: a comparison is wanted.
        delta.inexact |= probe.bulk || old != new;
        delta.after = Some((start + inserted.1, last));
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
