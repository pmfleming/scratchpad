//! The per-document fence index: the lines that open and close fenced code
//! blocks, known from the top of the document down to a frontier.
//!
//! The index lives on the UI thread. It is filled by [`FenceScanJob`]s that
//! run on the background analysis lane and deliver [`FenceScanBatch`]es, and
//! it is kept current across edits by [`FenceIndex::apply_edit`]. It never
//! reads document text itself.
mod edit;
mod entries;
#[cfg(test)]
mod test_support;
#[cfg(test)]
pub(crate) use entries::{STORED_ENTRY_BYTES, take_rewritten_entries};

use super::fence_edit::NextLine;
use super::fence_machine::FenceMachine;
use super::fence_scan::{FenceScanControl, FenceScanJob};
use super::{FenceChar, FenceEdit, FenceScanBatch, FenceScanStats, FenceScanStatus, LineClass};
use crate::app::domain::DocumentSnapshot;
use crate::app::memory_budget::{self, BudgetCategory};
use entries::FenceEntries;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Fence state of one line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FenceState {
    /// The scan has not reached this line, could not read it, or cannot
    /// establish its state (see `fence_machine`). Markdown treats the line
    /// as plain text.
    Unknown,
    /// The line is ordinary Markdown text at the top level.
    Outside,
    /// The line is Markdown text in a list item or a block quote, outside
    /// any code; `heading`: an ATX heading there. Never part of a grid
    /// table.
    Contained { heading: bool },
    /// The line belongs to a fenced code block, at the top level or in a
    /// container, including its opening and closing fence lines.
    Inside { marker: FenceChar, length: usize },
}

/// A line where the stored fence machine state changes: a fence opens or
/// closes, the state becomes unknown or known again, or the list item a
/// container may hold changes. States are stored canonical (see
/// `FenceMachine::canonical`): blank lines inside a container change
/// nothing. The index stores 16 bytes of each (`entries`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FenceEntry {
    pub(crate) line: usize,
    /// The state of the line itself (a closing fence line belongs to the
    /// block it closes).
    pub(crate) own: FenceMachine,
    /// The state of the lines after it.
    pub(crate) after: FenceMachine,
}

impl FenceEntry {
    fn machine_after(&self) -> FenceMachine {
        self.after
    }
}

/// Bytes one stored entry takes (16: its line and the state after it).
const ENTRY_BYTES: usize = entries::STORED_ENTRY_BYTES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FenceIndexStatus {
    /// Lines from the frontier on are unknown and no scan is running.
    Pending,
    /// A background scan is running from the frontier.
    Scanning,
    /// Every line is known.
    Complete,
    /// A read failed at the frontier; the scan stopped there.
    ReadFailed,
    /// The memory budget is spent; the scan stopped at the frontier.
    OverBudget,
}

/// Identifies what the fence states of a range of lines depend on, for the
/// layout cache. It changes when an edit changes the index and while the
/// frontier moves through the range, and stays put while a scan runs above
/// or below the range.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct FenceLayoutKey {
    pub(crate) edit_generation: u64,
    pub(crate) known_until: usize,
}

/// The running scan, in the scan's own line numbering (the snapshot it
/// reads). Lines below `valid_below` are unaffected by edits since it
/// started; `line_offset` maps its lines to the current document.
struct ActiveScan {
    id: u64,
    control: Arc<FenceScanControl>,
    line_offset: isize,
    valid_below: usize,
}

static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

fn next_generation() -> u64 {
    NEXT_GENERATION.fetch_add(1, Ordering::Relaxed)
}

pub(crate) struct FenceIndex {
    entries: FenceEntries,
    /// First line whose state is unknown.
    frontier: usize,
    /// The machine entering the frontier, exactly (stored entries leave out
    /// a container's blank-line flag): where a scan resumes.
    frontier_machine: FenceMachine,
    status: FenceIndexStatus,
    generation: u64,
    edit_generation: u64,
    entry_cap: usize,
    charged_bytes: usize,
    scan: Option<ActiveScan>,
    scan_stats: FenceScanStats,
}

impl Default for FenceIndex {
    fn default() -> Self {
        Self::new()
    }
}

impl FenceIndex {
    /// An empty index: every line unknown, nothing scanned yet.
    #[must_use]
    pub(crate) fn new() -> Self {
        Self::with_entry_cap(usize::MAX)
    }

    /// An index that holds at most `entry_cap` entries, besides the global
    /// memory budget.
    #[must_use]
    pub(crate) fn with_entry_cap(entry_cap: usize) -> Self {
        let generation = next_generation();
        Self {
            entries: FenceEntries::default(),
            frontier: 0,
            frontier_machine: FenceMachine::START,
            status: FenceIndexStatus::Pending,
            generation,
            edit_generation: generation,
            entry_cap,
            charged_bytes: 0,
            scan: None,
            scan_stats: FenceScanStats::default(),
        }
    }

    /// States of every line in `lines`, with one binary search.
    pub(crate) fn states(&self, lines: Range<usize>) -> impl Iterator<Item = FenceState> + '_ {
        self.line_states(lines).map(|(state, _)| state)
    }

    /// Whether every line of `lines` is known to be ordinary text at the top
    /// level: one binary search, then only the entries in `lines`.
    pub(crate) fn all_outside(&self, lines: Range<usize>) -> bool {
        if lines.is_empty() {
            return true;
        }
        let next = self
            .entries
            .partition(|entry_line| entry_line < lines.start);
        let outside = |line, next| self.state_with_next(line, next).0 == FenceState::Outside;
        let mut entries = (next..self.entries.len())
            .map_while(|index| Some((index, self.entries.get(index)?)))
            .take_while(|(_, entry)| entry.line < lines.end);
        lines.end <= self.frontier
            && outside(lines.start, next)
            && entries.all(|(index, entry)| {
                let after = entry.line + 1;
                outside(entry.line, index) && (after == lines.end || outside(after, index + 1))
            })
    }

    /// The runs of consecutive lines of `lines` known to be in fenced code
    /// blocks (their fence lines included), in order: one binary search,
    /// then only the entries in `lines` (a state changes only on an entry's
    /// line).
    pub(crate) fn code_runs(&self, lines: Range<usize>) -> impl Iterator<Item = Range<usize>> + '_ {
        let end = lines.end.min(self.frontier);
        let mut next = self
            .entries
            .partition(|entry_line| entry_line < lines.start);
        let mut line = lines.start;
        std::iter::from_fn(move || {
            let mut run = None;
            while line < end {
                while self
                    .entries
                    .get(next)
                    .is_some_and(|entry| entry.line < line)
                {
                    next += 1;
                }
                let (inside, until) = self.code_segment(line, next, end);
                match (inside, run) {
                    (true, None) => run = Some(line),
                    (false, Some(start)) => return Some(start..line),
                    _ => {}
                }
                line = until;
            }
            run.map(|start| start..end)
        })
    }

    /// Whether `line` is in a fenced code block, and the line (at most
    /// `end`) up to which that holds; `next` is the first entry not before
    /// `line`.
    fn code_segment(&self, line: usize, next: usize, end: usize) -> (bool, usize) {
        let inside = matches!(
            self.state_with_next(line, next).0,
            FenceState::Inside { .. }
        );
        let until = match self.entries.get(next) {
            Some(entry) if entry.line == line => line + 1,
            Some(entry) => entry.line.min(end),
            None => end,
        };
        (inside, until)
    }

    /// States of every line in `lines`, each with whether the line is a
    /// fence line of its block (the line that opens it or the one that
    /// closes it), with one binary search.
    pub(crate) fn line_states(
        &self,
        lines: Range<usize>,
    ) -> impl Iterator<Item = (FenceState, bool)> + '_ {
        let mut next = self
            .entries
            .partition(|entry_line| entry_line < lines.start);
        lines.map(move |line| {
            while self
                .entries
                .get(next)
                .is_some_and(|entry| entry.line < line)
            {
                next += 1;
            }
            self.state_with_next(line, next)
        })
    }

    /// A line's state, and whether it is a fence line: one where the state
    /// changes (it has an entry) that is in a block. The lines between a
    /// block's fence lines change nothing, so they have no entry.
    fn state_with_next(&self, line: usize, next: usize) -> (FenceState, bool) {
        if line >= self.frontier {
            return (FenceState::Unknown, false);
        }
        let entry = match self.entries.get(next) {
            Some(entry) if entry.line == line => Some(entry),
            _ => next
                .checked_sub(1)
                .and_then(|index| self.entries.get(index)),
        };
        let state = line_state(entry, line);
        let changes = entry.is_some_and(|entry| entry.line == line);
        (state, changes && matches!(state, FenceState::Inside { .. }))
    }

    /// The first line whose state is unknown.
    #[must_use]
    pub(crate) fn frontier(&self) -> usize {
        self.frontier
    }

    #[must_use]
    pub(crate) fn status(&self) -> FenceIndexStatus {
        self.status
    }

    /// How many fence lines it holds.
    #[must_use]
    pub(crate) fn entry_count(&self) -> usize {
        self.entries.len()
    }

    /// See [`FenceLayoutKey`].
    #[must_use]
    pub(crate) fn layout_key(&self, lines: Range<usize>) -> FenceLayoutKey {
        FenceLayoutKey {
            edit_generation: self.edit_generation,
            known_until: self.frontier.clamp(lines.start, lines.end.max(lines.start)),
        }
    }

    /// True when a background scan should be started from the frontier.
    #[must_use]
    pub(crate) fn needs_scan(&self) -> bool {
        self.status == FenceIndexStatus::Pending
    }

    /// Work of every scan step applied to this index, for measurement.
    #[must_use]
    pub(crate) fn scan_stats(&self) -> FenceScanStats {
        self.scan_stats
    }

    /// Bytes this index charges to the memory budget.
    #[must_use]
    pub(crate) fn charged_bytes(&self) -> usize {
        self.charged_bytes
    }

    /// Prepares a scan of `snapshot` from the frontier and returns the job to
    /// run on the analysis lane. Any running scan is cancelled first. The
    /// snapshot must be of the document as the index currently describes it.
    #[must_use = "the job must be queued, or the scan abandoned"]
    pub(crate) fn begin_scan(
        &mut self,
        job_id: u64,
        snapshot: DocumentSnapshot,
    ) -> Box<FenceScanJob> {
        self.cancel_scan();
        let control = Arc::new(FenceScanControl::default());
        let job = FenceScanJob::new(
            job_id,
            Arc::clone(&control),
            snapshot,
            self.frontier,
            self.frontier_machine,
            self.warm_up_state(),
            self.admissible_entries(),
        );
        self.scan = Some(ActiveScan {
            id: job_id,
            control,
            line_offset: 0,
            valid_below: usize::MAX,
        });
        self.status = FenceIndexStatus::Scanning;
        Box::new(job)
    }

    /// The job from [`Self::begin_scan`] could not be queued.
    pub(crate) fn abandon_scan(&mut self, job_id: u64) {
        if self.scan.as_ref().is_some_and(|scan| scan.id == job_id) {
            self.cancel_scan();
            self.status = FenceIndexStatus::Pending;
        }
    }

    /// Lets a scan that stopped on a read failure or on the memory budget be
    /// started again.
    pub(crate) fn clear_failure(&mut self) {
        if matches!(
            self.status,
            FenceIndexStatus::ReadFailed | FenceIndexStatus::OverBudget
        ) {
            self.status = FenceIndexStatus::Pending;
        }
    }

    /// The stored state entering the line before the frontier, when the scan
    /// must read that line to recover the flags the frontier machine lacks.
    fn warm_up_state(&self) -> Option<FenceMachine> {
        let previous = self.frontier.checked_sub(1)?;
        (!self.frontier_machine.has_context()).then(|| self.canonical_entering(previous))
    }

    fn cancel_scan(&mut self) {
        if let Some(scan) = self.scan.take() {
            scan.control.cancel();
        }
    }

    fn bump_generation(&mut self) {
        self.generation = next_generation();
    }

    fn bump_edit_generation(&mut self) {
        self.bump_generation();
        self.edit_generation = self.generation;
    }

    /// The stored (canonical) state of the fence machine before `line` is
    /// read.
    fn canonical_entering(&self, line: usize) -> FenceMachine {
        self.entry_before(line)
            .map_or(FenceMachine::START, |entry| entry.machine_after())
            .canonical()
    }

    /// The last entry on a line before `line`.
    fn entry_before(&self, line: usize) -> Option<FenceEntry> {
        let index = self.entries.partition(|entry_line| entry_line < line);
        index
            .checked_sub(1)
            .and_then(|index| self.entries.get(index))
    }

    /// Where a scan resumes at `line` (below which the entries are complete),
    /// and the machine it resumes with: the stored state, without the flags
    /// the entries leave out (whether a paragraph is open, whether the line
    /// before is blank), which the scan recovers from the line before
    /// ([`FenceMachine::resolved`]). Exact at the document start.
    fn exact_resume(&self, line: usize) -> (usize, FenceMachine) {
        if line == 0 {
            return (0, FenceMachine::START);
        }
        (line, self.canonical_entering(line).without_context())
    }

    /// Applies one batch from the running scan. Returns false when the batch
    /// belongs to a scan that is no longer running (it is then ignored).
    pub(crate) fn apply_batch(&mut self, batch: FenceScanBatch) -> bool {
        let Some(scan) = self.scan.as_ref().filter(|scan| scan.id == batch.job_id) else {
            return false;
        };
        let (offset, valid_below) = (scan.line_offset, scan.valid_below);
        self.scan_stats.merge(&batch.stats);
        let to_line = batch.to_line.min(valid_below);
        let clamped = to_line < batch.to_line;
        // A batch that reached the first edited line ended on text that has
        // changed since: its failure, its end or its next step was about
        // that text. The lines before it stand.
        let stale = batch.to_line >= valid_below;
        if shifted(batch.from_line, offset) != Some(self.frontier) || to_line < batch.from_line {
            // Defensive: a batch that does not continue the frontier.
            self.cancel_scan();
            self.status = FenceIndexStatus::Pending;
            return true;
        }
        let entries = batch.entries.iter().filter(|entry| entry.line < to_line);
        let admitted = self.push_scanned(entries, offset);
        let reached = match admitted {
            // The scan knows its machine exactly where it stopped.
            Ok(()) if !clamped => shifted(to_line, offset).map(|line| (line, batch.end_machine)),
            Ok(()) => shifted(to_line, offset).map(|line| self.exact_resume(line)),
            Err(line) => Some(self.exact_resume(line)),
        };
        let (frontier, machine) = reached.unwrap_or_else(|| self.exact_resume(self.frontier));
        self.frontier_machine = machine;
        if frontier != self.frontier {
            self.frontier = frontier;
            self.bump_generation();
        }
        self.finish_batch(admitted.is_err(), stale, &batch.status);
        self.charge();
        true
    }

    fn push_scanned<'a>(
        &mut self,
        entries: impl Iterator<Item = &'a FenceEntry>,
        offset: isize,
    ) -> Result<(), usize> {
        for entry in entries {
            let line = shifted(entry.line, offset).ok_or(self.frontier)?;
            if self.admit(1) == 0 {
                return Err(line);
            }
            self.entries.push(FenceEntry { line, ..*entry });
        }
        Ok(())
    }

    /// The status a batch leaves: `stale` when it reached an edited line,
    /// whose scan must then start again there.
    fn finish_batch(&mut self, over_budget: bool, stale: bool, status: &FenceScanStatus) {
        let next = if over_budget {
            Some(FenceIndexStatus::OverBudget)
        } else {
            match status {
                FenceScanStatus::Running if !stale => None,
                FenceScanStatus::Complete if !stale => Some(FenceIndexStatus::Complete),
                FenceScanStatus::ReadFailed(_) if !stale => Some(FenceIndexStatus::ReadFailed),
                FenceScanStatus::OverBudget if !stale => Some(FenceIndexStatus::OverBudget),
                FenceScanStatus::Running
                | FenceScanStatus::Complete
                | FenceScanStatus::ReadFailed(_)
                | FenceScanStatus::OverBudget
                | FenceScanStatus::Stopped
                | FenceScanStatus::Cancelled => Some(FenceIndexStatus::Pending),
            }
        };
        if let Some(next) = next {
            self.cancel_scan();
            self.status = next;
        }
    }

    /// How many more entries this index may hold now.
    fn admissible_entries(&self) -> usize {
        let by_cap = self.entry_cap.saturating_sub(self.entries.len());
        let spare = self.entries.capacity() - self.entries.len();
        let remaining = memory_budget::remaining(BudgetCategory::MarkdownFenceIndex);
        let by_budget =
            spare.saturating_add(usize::try_from(remaining).unwrap_or(usize::MAX) / ENTRY_BYTES);
        by_cap.min(by_budget)
    }

    /// Makes room for up to `count` more entries within the cap and the
    /// budget; returns how many fit.
    fn admit(&mut self, count: usize) -> usize {
        let admissible = self.admissible_entries();
        let fits = count.min(admissible);
        let spare = self.entries.capacity() - self.entries.len();
        if fits > spare {
            // Grow by doubling, as `Vec` would, but never past what the cap
            // and the budget allow.
            let needed = fits - spare;
            let growth = self
                .entries
                .capacity()
                .max(needed)
                .min(admissible - spare)
                .max(needed);
            self.entries.reserve_exact(spare + growth);
            self.charge();
        }
        fits
    }

    fn charge(&mut self) {
        let bytes = self.entries.capacity() * ENTRY_BYTES;
        if bytes > self.charged_bytes {
            memory_budget::record_alloc(
                BudgetCategory::MarkdownFenceIndex,
                bytes - self.charged_bytes,
            );
        } else if bytes < self.charged_bytes {
            memory_budget::record_free(
                BudgetCategory::MarkdownFenceIndex,
                self.charged_bytes - bytes,
            );
        }
        self.charged_bytes = bytes;
    }
}

impl Drop for FenceIndex {
    fn drop(&mut self) {
        self.cancel_scan();
        memory_budget::record_free(BudgetCategory::MarkdownFenceIndex, self.charged_bytes);
    }
}

/// The state of `line`, given the last entry at or before it.
fn line_state(entry: Option<FenceEntry>, line: usize) -> FenceState {
    match entry {
        Some(entry) if entry.line == line => entry.own.state(),
        Some(entry) => entry.after.following().state(),
        None => FenceState::Outside,
    }
}

fn shifted(line: usize, delta: isize) -> Option<usize> {
    line.checked_add_signed(delta)
}

/// The edited lines, as [`FenceEdit::Lines`] describes them.
struct LinesEdit<'a> {
    first: usize,
    removed_breaks: usize,
    new_lines: &'a [LineClass],
    previous: Option<&'a LineClass>,
    next_line: Option<&'a NextLine>,
}

impl FenceIndex {
    /// Applies an edit made to the document. Reads no text: `edit` carries
    /// the classification of the edited lines (see [`FenceEdit`]).
    ///
    /// An edit that leaves every fence line in place only shifts the entries
    /// after it, lazily (`entries`: O(1) for repeated edits in one place).
    /// One that adds, removes or changes a fence line so that the
    /// state after the edited lines differs moves the frontier back to just
    /// after them; the scan must then resume from there.
    pub(crate) fn apply_edit(&mut self, edit: &FenceEdit) {
        match edit {
            FenceEdit::Rescan { first_line } => self.rescan_from(*first_line),
            FenceEdit::Lines {
                first_line,
                removed_breaks,
                new_lines,
                previous,
                next_line,
            } => self.replace_lines(&LinesEdit {
                first: *first_line,
                removed_breaks: *removed_breaks,
                new_lines,
                previous: previous.as_ref(),
                next_line: next_line.as_ref(),
            }),
        }
        self.charge();
    }
}
