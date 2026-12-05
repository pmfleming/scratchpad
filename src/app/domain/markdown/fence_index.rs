//! The per-document fence index: the lines that open and close fenced code
//! blocks, known from the top of the document down to a frontier.
//!
//! The index lives on the UI thread. It is filled by [`FenceScanJob`]s that
//! run on the background analysis lane and deliver [`FenceScanBatch`]es, and
//! it is kept current across edits by [`FenceIndex::apply_edit`]. It never
//! reads document text itself.
mod entries;
#[cfg(test)]
pub(crate) use entries::take_rewritten_entries;

use super::fence_line::LineClass;
use super::fence_machine::FenceMachine;
use super::fence_scan::{FenceScanControl, FenceScanJob};
use super::{FenceChar, FenceEdit, FenceScanBatch, FenceScanStats, FenceScanStatus};
use crate::app::domain::DocumentSnapshot;
use crate::app::memory_budget::{self, BudgetCategory};
use entries::FenceEntries;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Fence state of one line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FenceState {
    /// The scan has not reached this line, could not read it, or cannot
    /// establish its state (see `fence_machine`). Markdown treats the line
    /// as plain text.
    Unknown,
    /// The line is ordinary Markdown text.
    Outside,
    /// The line belongs to a fenced code block, including its opening and
    /// closing fence lines.
    Inside { marker: FenceChar, length: usize },
}

/// A line where the fence state changes: a fence opens or closes, or the
/// state becomes unknown or known again. 24 bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FenceEntry {
    pub line: usize,
    /// The state of the line itself (a closing fence line belongs to the
    /// block it closes).
    pub(crate) own: FenceMachine,
    /// The state of the lines after it.
    pub(crate) after: FenceMachine,
}

impl FenceEntry {
    /// The fence state of the entry's line.
    #[must_use]
    pub fn state(&self) -> FenceState {
        self.own.state()
    }

    fn machine_after(&self) -> FenceMachine {
        self.after
    }
}

const ENTRY_BYTES: usize = std::mem::size_of::<FenceEntry>();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FenceIndexStatus {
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
pub struct FenceLayoutKey {
    pub edit_generation: u64,
    pub known_until: usize,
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

pub struct FenceIndex {
    entries: FenceEntries,
    /// First line whose state is unknown.
    frontier: usize,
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
    pub fn new() -> Self {
        Self::with_entry_cap(usize::MAX)
    }

    /// An index that holds at most `entry_cap` entries, besides the global
    /// memory budget.
    #[must_use]
    pub fn with_entry_cap(entry_cap: usize) -> Self {
        let generation = next_generation();
        Self {
            entries: FenceEntries::default(),
            frontier: 0,
            status: FenceIndexStatus::Pending,
            generation,
            edit_generation: generation,
            entry_cap,
            charged_bytes: 0,
            scan: None,
            scan_stats: FenceScanStats::default(),
        }
    }

    /// Fence state of `line`; a binary search over the fence lines.
    #[must_use]
    pub fn state_at(&self, line: usize) -> FenceState {
        if line >= self.frontier {
            return FenceState::Unknown;
        }
        let index = self.entries.partition(|entry_line| entry_line <= line);
        line_state(
            index
                .checked_sub(1)
                .and_then(|index| self.entries.get(index)),
            line,
        )
    }

    /// States of every line in `lines`, with one binary search.
    pub fn states(&self, lines: Range<usize>) -> impl Iterator<Item = FenceState> + '_ {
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

    fn state_with_next(&self, line: usize, next: usize) -> FenceState {
        if line >= self.frontier {
            return FenceState::Unknown;
        }
        let entry = match self.entries.get(next) {
            Some(entry) if entry.line == line => Some(entry),
            _ => next
                .checked_sub(1)
                .and_then(|index| self.entries.get(index)),
        };
        line_state(entry, line)
    }

    /// The first line whose state is unknown.
    #[must_use]
    pub fn frontier(&self) -> usize {
        self.frontier
    }

    #[must_use]
    pub fn status(&self) -> FenceIndexStatus {
        self.status
    }

    /// The fence lines above the frontier, in line order.
    pub fn entries(&self) -> impl Iterator<Item = FenceEntry> + '_ {
        self.entries.iter()
    }

    /// How many fence lines it holds.
    #[must_use]
    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    /// Entries it has room for, which it charges for.
    #[must_use]
    pub fn entry_capacity(&self) -> usize {
        self.entries.capacity()
    }

    /// Changes whenever any answer of [`Self::state_at`] may have changed:
    /// edits, scan progress, resets. Unique across all indexes.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// See [`FenceLayoutKey`].
    #[must_use]
    pub fn layout_key(&self, lines: Range<usize>) -> FenceLayoutKey {
        FenceLayoutKey {
            edit_generation: self.edit_generation,
            known_until: self.frontier.clamp(lines.start, lines.end.max(lines.start)),
        }
    }

    /// True when a background scan should be started from the frontier.
    #[must_use]
    pub fn needs_scan(&self) -> bool {
        self.status == FenceIndexStatus::Pending
    }

    /// Work of every scan step applied to this index, for measurement.
    #[must_use]
    pub fn scan_stats(&self) -> FenceScanStats {
        self.scan_stats
    }

    /// Bytes this index charges to the memory budget.
    #[must_use]
    pub fn charged_bytes(&self) -> usize {
        self.charged_bytes
    }

    /// Prepares a scan of `snapshot` from the frontier and returns the job to
    /// run on the analysis lane. Any running scan is cancelled first. The
    /// snapshot must be of the document as the index currently describes it.
    #[must_use = "the job must be queued, or the scan abandoned"]
    pub fn begin_scan(&mut self, job_id: u64, snapshot: DocumentSnapshot) -> Box<FenceScanJob> {
        self.cancel_scan();
        let control = Arc::new(FenceScanControl::default());
        let job = FenceScanJob::new(
            job_id,
            Arc::clone(&control),
            snapshot,
            self.frontier,
            self.machine_entering(self.frontier),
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
    pub fn abandon_scan(&mut self, job_id: u64) {
        if self.scan.as_ref().is_some_and(|scan| scan.id == job_id) {
            self.cancel_scan();
            self.status = FenceIndexStatus::Pending;
        }
    }

    /// Lets a scan that stopped on a read failure or on the memory budget be
    /// started again.
    pub fn clear_failure(&mut self) {
        if matches!(
            self.status,
            FenceIndexStatus::ReadFailed | FenceIndexStatus::OverBudget
        ) {
            self.status = FenceIndexStatus::Pending;
        }
    }

    /// Forgets everything: every line unknown, any scan cancelled.
    pub fn reset(&mut self) {
        self.cancel_scan();
        self.entries.clear();
        self.charge();
        self.frontier = 0;
        self.status = FenceIndexStatus::Pending;
        self.bump_edit_generation();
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

    /// State of the fence machine before `line` is read.
    fn machine_entering(&self, line: usize) -> FenceMachine {
        let index = self.entries.partition(|entry_line| entry_line < line);
        index
            .checked_sub(1)
            .and_then(|index| self.entries.get(index))
            .map_or(FenceMachine::Outside, |entry| entry.machine_after())
    }

    /// Applies one batch from the running scan. Returns false when the batch
    /// belongs to a scan that is no longer running (it is then ignored).
    pub fn apply_batch(&mut self, batch: FenceScanBatch) -> bool {
        let Some(scan) = self.scan.as_ref().filter(|scan| scan.id == batch.job_id) else {
            return false;
        };
        let (offset, valid_below) = (scan.line_offset, scan.valid_below);
        self.scan_stats.merge(&batch.stats);
        let to_line = batch.to_line.min(valid_below);
        let clamped = to_line < batch.to_line;
        if shifted(batch.from_line, offset) != Some(self.frontier) || to_line < batch.from_line {
            // Defensive: a batch that does not continue the frontier.
            self.cancel_scan();
            self.status = FenceIndexStatus::Pending;
            return true;
        }
        let entries = batch.entries.iter().filter(|entry| entry.line < to_line);
        let admitted = self.push_scanned(entries, offset);
        let reached = match admitted {
            Ok(()) => shifted(to_line, offset).unwrap_or(self.frontier),
            Err(line) => line,
        };
        if reached != self.frontier {
            self.frontier = reached;
            self.bump_generation();
        }
        self.finish_batch(admitted.is_err(), clamped, &batch.status);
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

    fn finish_batch(&mut self, over_budget: bool, clamped: bool, status: &FenceScanStatus) {
        let next = if over_budget {
            Some(FenceIndexStatus::OverBudget)
        } else {
            match status {
                FenceScanStatus::Running if !clamped => None,
                FenceScanStatus::Complete if !clamped => Some(FenceIndexStatus::Complete),
                FenceScanStatus::ReadFailed(_) if !clamped => Some(FenceIndexStatus::ReadFailed),
                FenceScanStatus::OverBudget if !clamped => Some(FenceIndexStatus::OverBudget),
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

    /// Applies an edit made to the document. Reads no text: `edit` carries
    /// the classification of the edited lines (see [`FenceEdit`]).
    ///
    /// An edit that leaves every fence line in place only shifts the entries
    /// after it, lazily (`entries`: O(1) for repeated edits in one place).
    /// One that adds, removes or changes a fence line so that the
    /// state after the edited lines differs moves the frontier back to just
    /// after them; the scan must then resume from there.
    pub fn apply_edit(&mut self, edit: &FenceEdit) {
        match edit {
            FenceEdit::Rescan { first_line } => self.rescan_from(*first_line),
            FenceEdit::Lines {
                first_line,
                removed_breaks,
                new_lines,
            } => self.replace_lines(*first_line, *removed_breaks, new_lines),
        }
        self.charge();
    }

    fn rescan_from(&mut self, line: usize) {
        if line >= self.frontier {
            self.edit_past_frontier(line);
            return;
        }
        self.cancel_scan();
        self.truncate_from(line);
        self.frontier = line;
        self.status = FenceIndexStatus::Pending;
        self.bump_edit_generation();
    }

    fn replace_lines(&mut self, first: usize, removed_breaks: usize, new_lines: &[LineClass]) {
        if first >= self.frontier {
            self.edit_past_frontier(first);
            return;
        }
        let Some(new_last) = (first + new_lines.len()).checked_sub(1) else {
            self.rescan_from(first);
            return;
        };
        let old_last = first.saturating_add(removed_breaks);
        let mut machine = self.machine_entering(first);
        let replacement: Vec<FenceEntry> = new_lines
            .iter()
            .enumerate()
            .filter_map(|(offset, class)| machine.entry_for_line(first + offset, class))
            .collect();
        let unchanged_after =
            old_last < self.frontier && machine == self.machine_entering(old_last + 1);
        let tail_start = self.entries.partition(|entry_line| entry_line <= old_last);
        let head_end = self.entries.partition(|entry_line| entry_line < first);
        if unchanged_after {
            let delta = new_last as isize - old_last as isize;
            self.entries.shift_from(tail_start, delta);
            self.frontier = shifted(self.frontier, delta).unwrap_or(new_last + 1);
            if let Some(scan) = self.scan.as_mut() {
                scan.line_offset += delta;
            }
        } else {
            self.cancel_scan();
            self.entries.truncate(tail_start);
            self.frontier = new_last + 1;
            self.status = FenceIndexStatus::Pending;
        }
        self.splice_entries(head_end, tail_start, replacement, first);
        self.bump_edit_generation();
    }

    fn splice_entries(
        &mut self,
        from: usize,
        to: usize,
        replacement: Vec<FenceEntry>,
        first: usize,
    ) {
        let to = to.min(self.entries.len());
        let removed = to.saturating_sub(from);
        if replacement.len() > removed
            && self.admit(replacement.len() - removed) < replacement.len() - removed
        {
            // No room for the new fence lines: forget from the edit on.
            self.cancel_scan();
            self.truncate_from(first);
            self.frontier = first;
            self.status = FenceIndexStatus::OverBudget;
            return;
        }
        self.entries.splice(from, to, replacement);
    }

    fn truncate_from(&mut self, line: usize) {
        let keep = self.entries.partition(|entry_line| entry_line < line);
        self.entries.truncate(keep);
    }

    /// An edit from `line` on, at or past the frontier. One at the frontier
    /// of a scan that stopped there (a read failure or the memory budget;
    /// a reset is a rescan from line 0) changed the text the scan stopped
    /// on, so it may be tried once more. Nothing else retries a stopped
    /// scan, apart from switching Markdown on again
    /// ([`Self::clear_failure`]), so a failure that persists costs one
    /// attempt per change, never one per frame.
    fn edit_past_frontier(&mut self, line: usize) {
        if line == self.frontier {
            self.clear_failure();
        }
        self.limit_scan(line);
    }

    /// An edit at or after `line` (current numbering), which is at or past
    /// the frontier: lines before it are unchanged, so the running scan's
    /// results stay valid only above it.
    fn limit_scan(&mut self, line: usize) {
        let Some(scan) = self.scan.as_mut() else {
            return;
        };
        let Some(scan_line) = shifted(line, -scan.line_offset) else {
            self.cancel_scan();
            self.status = FenceIndexStatus::Pending;
            return;
        };
        scan.valid_below = scan.valid_below.min(scan_line);
        scan.control.stop_at(scan.valid_below);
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
        Some(entry) => entry.after.state(),
        None => FenceState::Outside,
    }
}

fn shifted(line: usize, delta: isize) -> Option<usize> {
    line.checked_add_signed(delta)
}
