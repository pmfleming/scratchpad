//! A background scan that fills a [`FenceIndex`] from a document snapshot.
//!
//! The job runs on the analysis lane in bounded steps. Each step reads about
//! [`FENCE_SCAN_STEP_BYTES`] of text with fallible reads (most documents are
//! bound to the chunk store, so text may have to be read from disk), so the
//! lane can serve other requests, notice a cancellation, or honour a stop line
//! between steps. Results are published as [`FenceScanBatch`]es: after the
//! first step, so the top of the document is known at once, then at most every
//! [`FENCE_SCAN_PUBLISH_INTERVAL`], whenever a batch holds
//! [`BATCH_MAX_ENTRIES`] entries, and when the job ends.
//!
//! [`FenceIndex`]: super::FenceIndex
use super::fence_line::{FenceLineScanner, LineClass};
use super::fence_machine::FenceMachine;
use super::table_views::{PlacedTables, Placing, SavedTables};
use super::{FenceEntry, FenceState};
use crate::app::capacity_metrics;
use crate::app::domain::DocumentSnapshot;
use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Text read per step. A step reads whole pieces, so it may read up to one
/// piece (at most 256 KiB) more than this. Large enough that a step's fixed costs (seeking the
/// piece tree, publishing checks) vanish, small enough that a step takes
/// about a millisecond, so cancellation and other analysis requests wait at
/// most that long.
pub(crate) const FENCE_SCAN_STEP_BYTES: usize = 1024 * 1024;

/// Most frequent publication of progress. Each publication wakes the UI for
/// one frame.
pub(crate) const FENCE_SCAN_PUBLISH_INTERVAL: Duration = Duration::from_millis(50);

/// Most entries in one batch. A step stops at the line that fills it and
/// publishes it (the next step resumes at the next line), so a pathological
/// document (every line a fence) never buffers more, and the UI thread
/// admits at most this many entries at a time.
pub(crate) const BATCH_MAX_ENTRIES: usize = 64 * 1024;

/// Shared between the index (UI thread) and its running job.
#[derive(Debug)]
pub(crate) struct FenceScanControl {
    cancelled: AtomicBool,
    /// The job stops before this line (its own numbering).
    stop_line: AtomicUsize,
}

impl Default for FenceScanControl {
    fn default() -> Self {
        Self {
            cancelled: AtomicBool::new(false),
            stop_line: AtomicUsize::new(usize::MAX),
        }
    }
}

impl FenceScanControl {
    pub(crate) fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub(crate) fn stop_at(&self, line: usize) {
        self.stop_line.fetch_min(line, Ordering::AcqRel);
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    fn stop_line(&self) -> usize {
        self.stop_line.load(Ordering::Acquire)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FenceScanStatus {
    /// More batches follow.
    Running,
    /// The batch reaches the end of the document.
    Complete,
    /// The job reached its stop line (an edit below the frontier).
    Stopped,
    /// A read failed at `to_line`; lines from there on stay unknown.
    ReadFailed(String),
    /// The entry allowance (memory budget) was spent at `to_line`.
    OverBudget,
    /// The index cancelled the job; the batch carries nothing.
    Cancelled,
}

/// Timing of the steps a batch covers, for measurement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FenceScanStats {
    pub(crate) steps: u64,
    pub(crate) bytes: u64,
    pub(crate) lines: u64,
    pub(crate) total_step_ns: u64,
    pub(crate) max_step_ns: u64,
    pub(crate) max_step_bytes: u64,
}

impl FenceScanStats {
    /// Adds the steps of `other`.
    pub(crate) fn merge(&mut self, other: &Self) {
        self.steps += other.steps;
        self.bytes = self.bytes.saturating_add(other.bytes);
        self.lines = self.lines.saturating_add(other.lines);
        self.total_step_ns = self.total_step_ns.saturating_add(other.total_step_ns);
        self.max_step_ns = self.max_step_ns.max(other.max_step_ns);
        self.max_step_bytes = self.max_step_bytes.max(other.max_step_bytes);
    }

    fn record(&mut self, bytes: usize, lines: usize, elapsed: Duration) {
        let nanos = u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX);
        self.steps += 1;
        self.bytes = self.bytes.saturating_add(bytes as u64);
        self.lines = self.lines.saturating_add(lines as u64);
        self.total_step_ns = self.total_step_ns.saturating_add(nanos);
        self.max_step_ns = self.max_step_ns.max(nanos);
        self.max_step_bytes = self.max_step_bytes.max(bytes as u64);
    }
}

/// Lines `from_line..to_line` (the job's numbering) are now known; `entries`
/// are the fence lines among them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FenceScanBatch {
    pub(crate) job_id: u64,
    pub(crate) from_line: usize,
    pub(crate) to_line: usize,
    pub(crate) entries: Vec<FenceEntry>,
    /// The machine entering `to_line`, exactly (entries store states
    /// canonical, without a container's blank-line flag).
    pub(crate) end_machine: FenceMachine,
    pub(crate) status: FenceScanStatus,
    pub(crate) stats: FenceScanStats,
    /// The document's saved tables (see [`FenceScanJob::place_tables`]), in
    /// the job's first batch.
    pub(crate) placed: Option<Box<PlacedTables>>,
}

impl FenceScanBatch {
    /// Progress to `to_line` with no fence line and nothing open: a
    /// running scan's batch over plain text, for tests.
    #[cfg(test)]
    pub(crate) fn plain_progress(job_id: u64, from_line: usize, to_line: usize) -> Self {
        Self {
            job_id,
            from_line,
            to_line,
            entries: Vec::new(),
            end_machine: FenceMachine::START,
            status: FenceScanStatus::Running,
            stats: FenceScanStats::default(),
            placed: None,
        }
    }
}

/// What one step produced.
pub(crate) struct FenceScanStep {
    /// A batch to deliver to the index, when one is due.
    pub(crate) batch: Option<FenceScanBatch>,
    /// The job has ended; drop it.
    pub(crate) finished: bool,
}

pub(crate) struct FenceScanJob {
    id: u64,
    control: Arc<FenceScanControl>,
    snapshot: DocumentSnapshot,
    /// First line not yet complete.
    next_line: usize,
    /// Char offset of the next unread char; resolved on the first step.
    position: Option<usize>,
    scanner: FenceLineScanner,
    machine: FenceMachine,
    /// The stored state entering the line before the first, which the job
    /// reads first, publishing nothing, to recover the flags `machine` lacks
    /// (see [`FenceMachine::resolved`]).
    warm_up: Option<FenceMachine>,
    pending: Vec<FenceEntry>,
    pending_from: usize,
    allowance: usize,
    stats: FenceScanStats,
    last_publish: Option<Instant>,
    finished: bool,
    /// Saved tables to find before the scan.
    placing: Option<Box<Placing>>,
    placed: Option<Box<PlacedTables>>,
    /// For a search for tables: the lines above delimiter rows.
    headers: Option<Vec<usize>>,
}

/// How a step ended, besides running out of its byte budget.
enum StepEnd {
    Budget,
    EndOfText,
    /// The pending batch reached [`BATCH_MAX_ENTRIES`]: publish it now; the
    /// next step resumes at the start of the next line.
    Full,
    Stop(FenceScanStatus),
}

impl FenceScanJob {
    pub(super) fn new(
        id: u64,
        control: Arc<FenceScanControl>,
        snapshot: DocumentSnapshot,
        first_line: usize,
        machine: FenceMachine,
        warm_up: Option<FenceMachine>,
        allowance: usize,
    ) -> Self {
        let warm_up = warm_up.filter(|_| first_line > 0 && !machine.has_context());
        let wanted = warm_up.unwrap_or(machine).html_ends_wanted();
        Self {
            id,
            control,
            snapshot,
            next_line: first_line - usize::from(warm_up.is_some()),
            position: None,
            scanner: FenceLineScanner::wanting(wanted),
            machine,
            warm_up,
            pending: Vec::new(),
            pending_from: first_line,
            allowance,
            stats: FenceScanStats::default(),
            last_publish: None,
            finished: false,
            placing: None,
            placed: None,
            headers: None,
        }
    }

    /// Finds the document's tables `saved` first; they come with the first
    /// batch, so that no table is shown otherwise before.
    pub(crate) fn place_tables(&mut self, saved: SavedTables) {
        self.placing = Some(Box::new(Placing::new(saved)));
    }

    /// A scan of the whole of `snapshot` that only looks for the headers of
    /// tables.
    pub(super) fn for_headers(snapshot: DocumentSnapshot) -> Box<Self> {
        let control = Arc::new(FenceScanControl::default());
        let start = FenceMachine::START;
        let mut job = Self::new(0, control, snapshot, 0, start, None, usize::MAX);
        job.headers = Some(Vec::new());
        Box::new(job)
    }

    /// The lines that may be headers, found by [`Self::for_headers`].
    pub(super) fn take_headers(&mut self) -> Vec<usize> {
        self.headers.take().unwrap_or_default()
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// Runs one bounded step of at most `step_bytes` (plus the rest of the
    /// piece the budget ends in).
    pub(crate) fn step(&mut self, step_bytes: usize) -> FenceScanStep {
        if self.finished {
            return FenceScanStep {
                batch: None,
                finished: true,
            };
        }
        if self.control.is_cancelled() {
            return self.finish(FenceScanStatus::Cancelled);
        }
        if let Some(placing) = &mut self.placing {
            let Some(placed) = placing.step(&self.snapshot, step_bytes) else {
                return FenceScanStep {
                    batch: None,
                    finished: false,
                };
            };
            self.placing = None;
            self.placed = Some(Box::new(placed));
        }
        let started = Instant::now();
        let lines_before = self.next_line;
        let (end, bytes) = self.read_step(step_bytes);
        let lines = self.next_line - lines_before;
        self.stats.record(bytes, lines, started.elapsed());
        capacity_metrics::record_markdown_fence_index_build();
        capacity_metrics::record_markdown_parse_lines(lines);
        capacity_metrics::record_markdown_read_beyond_slice(bytes);
        match end {
            StepEnd::Budget => self.maybe_publish(),
            StepEnd::Full => FenceScanStep {
                batch: Some(self.take_batch(FenceScanStatus::Running)),
                finished: false,
            },
            StepEnd::EndOfText => self.finish(FenceScanStatus::Complete),
            StepEnd::Stop(status) => self.finish(status),
        }
    }

    fn read_step(&mut self, step_bytes: usize) -> (StepEnd, usize) {
        let stop_line = self.control.stop_line();
        if self.next_line >= stop_line {
            return (StepEnd::Stop(FenceScanStatus::Stopped), 0);
        }
        let start = match self.step_start() {
            Ok(start) => start,
            Err(end) => return (end, 0),
        };
        let snapshot = self.snapshot.clone();
        let tree = snapshot.piece_tree();
        let end_char = tree.len_chars();
        let mut bytes = 0;

        for span in tree.try_spans_for_range(start..end_char) {
            let span = match span {
                Ok(span) => span,
                Err(error) => {
                    let status = FenceScanStatus::ReadFailed(error.to_string());
                    return (StepEnd::Stop(status), bytes);
                }
            };
            bytes += span.text.len();
            let position = span.char_start + span.char_len;
            if let Some(end) = self.scan_text(span.text.as_bytes(), stop_line) {
                return (self.halt(end), bytes);
            }
            if bytes >= step_bytes && position < end_char {
                self.position = Some(position);
                return (StepEnd::Budget, bytes);
            }
        }
        (self.finish_text(end_char, stop_line), bytes)
    }

    /// Where the step starts: where the last one stopped, or where the next
    /// line starts.
    fn step_start(&mut self) -> Result<usize, StepEnd> {
        if let Some(position) = self.position {
            return Ok(position);
        }
        match self.resolve_start() {
            Ok(Some(position)) => Ok(position),
            Ok(None) => Err(StepEnd::EndOfText),
            Err(error) => Err(StepEnd::Stop(FenceScanStatus::ReadFailed(error))),
        }
    }

    /// The text ended at `end_char`: its last line, which no `\n` ends, is
    /// complete.
    fn finish_text(&mut self, end_char: usize, stop_line: usize) -> StepEnd {
        self.position = Some(end_char);
        let last = self.scanner.finish_line();
        match self.complete_line(&last, stop_line) {
            ControlFlow::Continue(_) => StepEnd::EndOfText,
            ControlFlow::Break(end) => self.halt(end),
        }
    }

    /// The step stopped inside the text. A full batch stopped right after a
    /// line break: the next step starts afresh at the next line, its start
    /// found from line metadata ([`Self::resolve_start`]).
    fn halt(&mut self, end: StepEnd) -> StepEnd {
        if matches!(end, StepEnd::Full) {
            self.position = None;
            self.scanner = FenceLineScanner::wanting(self.machine.html_ends_wanted());
        }
        end
    }

    /// Char offset where the first line starts; `None` past the end.
    fn resolve_start(&mut self) -> Result<Option<usize>, String> {
        let tree = self.snapshot.piece_tree();
        if self.next_line > tree.metrics().newlines {
            return Ok(None);
        }
        let line = self.next_line;
        let _pin = tree
            .pin_lines(line..line)
            .map_err(|error| error.to_string())?;
        let start = tree.line_info(line).start_char;
        self.position = Some(start);
        Ok(Some(start))
    }

    /// Classifies `text`, completing lines as `\n`s pass. Returns why it
    /// stopped early: the stop line, the entry allowance, or a full batch.
    fn scan_text(&mut self, text: &[u8], stop_line: usize) -> Option<StepEnd> {
        let mut scanner = self.scanner;
        let mut stopped = None;
        let flow = scanner.feed(text, |class| match self.complete_line(class, stop_line) {
            ControlFlow::Continue(wanted) => ControlFlow::Continue(wanted),
            ControlFlow::Break(end) => {
                stopped = Some(end);
                ControlFlow::Break(())
            }
        });
        self.scanner = scanner;
        if flow.is_break() { stopped } else { None }
    }

    /// Applies the line just classified; continues with the HTML end markers
    /// the next line must be read for.
    fn complete_line(&mut self, class: &LineClass, stop_line: usize) -> ControlFlow<StepEnd, u8> {
        let line = self.next_line;
        if line >= stop_line {
            return ControlFlow::Break(StepEnd::Stop(FenceScanStatus::Stopped));
        }
        if let Some(before) = self.warm_up {
            self.warm_up = None;
            self.machine = FenceMachine::resolved(before, class, self.machine);
            self.next_line = line + 1;
            return ControlFlow::Continue(self.machine.html_ends_wanted());
        }
        let mut machine = self.machine;
        if let Some(entry) = machine.entry_for_line(line, class) {
            if self.allowance == 0 {
                // This line stays unknown, so the index never holds a fence
                // opening without the state that follows from it.
                return ControlFlow::Break(StepEnd::Stop(FenceScanStatus::OverBudget));
            }
            self.allowance -= 1;
            self.pending.push(entry);
        }
        self.machine = machine;
        self.next_line = line + 1;
        if let Some(headers) = &mut self.headers
            && class.delimiter_row()
            && line > 0
            && machine.state() == FenceState::Outside
        {
            headers.push(line - 1);
        }
        if self.pending.len() >= BATCH_MAX_ENTRIES {
            return ControlFlow::Break(StepEnd::Full);
        }
        ControlFlow::Continue(self.machine.html_ends_wanted())
    }

    fn maybe_publish(&mut self) -> FenceScanStep {
        let due = self
            .last_publish
            .is_none_or(|at| at.elapsed() >= FENCE_SCAN_PUBLISH_INTERVAL);
        FenceScanStep {
            batch: due.then(|| self.take_batch(FenceScanStatus::Running)),
            finished: false,
        }
    }

    fn finish(&mut self, status: FenceScanStatus) -> FenceScanStep {
        self.finished = true;
        FenceScanStep {
            batch: Some(self.take_batch(status)),
            finished: true,
        }
    }

    fn take_batch(&mut self, status: FenceScanStatus) -> FenceScanBatch {
        self.last_publish = Some(Instant::now());
        let from_line = std::mem::replace(&mut self.pending_from, self.next_line);
        FenceScanBatch {
            job_id: self.id,
            from_line,
            to_line: self.next_line,
            entries: std::mem::take(&mut self.pending),
            end_machine: self.machine,
            status,
            stats: std::mem::take(&mut self.stats),
            placed: self.placed.take(),
        }
    }
}
