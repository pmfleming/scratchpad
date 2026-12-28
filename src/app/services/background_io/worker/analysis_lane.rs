use super::{LaneEndpoints, LaneOutcome};
use crate::app::capacity_metrics::{self, BackgroundIoLane};
use crate::app::domain::buffer::BufferLength;
use crate::app::domain::markdown::{BATCH_MAX_ENTRIES, FENCE_SCAN_STEP_BYTES, FenceScanJob};
use crate::app::domain::{DocumentSnapshot, TextArtifactSummary, TextFormatMetadata};
use crate::app::services::background_io::LineBaseline;
use crate::app::services::background_io::types::{
    BackgroundIoRequest, BackgroundIoResult, OutstandingFenceBatch,
};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvError, RecvTimeoutError, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

/// Most fence entries the lane lets wait in batches the UI thread has not
/// applied yet, across all scans. While that many wait, the lane runs no
/// scan step (and serves other requests): a scan cannot queue batches
/// faster than the UI admits them. A step publishes at most
/// [`BATCH_MAX_ENTRIES`], so the batches waiting never hold more than this
/// plus one batch (three batches, 4.5 MiB).
const MAX_OUTSTANDING_FENCE_ENTRIES: usize = 2 * BATCH_MAX_ENTRIES;

/// How long the lane waits for a request before looking again whether the
/// UI thread has taken its batches.
const THROTTLED_WAIT: Duration = Duration::from_millis(1);

/// The analysis lane serves its requests in order. Markdown fence scans are
/// long-running jobs: the lane keeps them and alternates, running one bounded
/// step of one job (round-robin) after each request, and steps back to back
/// while no request waits. A request therefore waits at most one step for a
/// scan, and a scan keeps progressing however many requests arrive, unless
/// the UI thread falls behind applying its batches (see
/// [`MAX_OUTSTANDING_FENCE_ENTRIES`]).
pub(in crate::app::services::background_io) fn spawn_analysis_lane(endpoints: LaneEndpoints) {
    thread::spawn(move || run_analysis_lane(endpoints));
}

fn run_analysis_lane(
    LaneEndpoints {
        request_rx,
        result_tx,
        lane_depths,
    }: LaneEndpoints,
) {
    let mut scans = FenceScans::default();
    let mut send = |result| result_tx.send(result).is_ok();
    while let Ok(request) = receive(&request_rx, &scans) {
        if request.is_some() {
            lane_depths.decrement(BackgroundIoLane::Analysis);
        }
        if !turn(request, &mut scans, &mut send) {
            return;
        }
    }
}

/// The next request, if one waits: with no scan the lane blocks for one,
/// while scans are throttled it waits [`THROTTLED_WAIT`], otherwise it only
/// looks. An error once every sender is gone.
fn receive(
    request_rx: &Receiver<BackgroundIoRequest>,
    scans: &FenceScans,
) -> Result<Option<BackgroundIoRequest>, RecvError> {
    if scans.is_empty() {
        return request_rx.recv().map(Some);
    }
    if scans.throttled() {
        return match request_rx.recv_timeout(THROTTLED_WAIT) {
            Ok(request) => Ok(Some(request)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err(RecvError),
        };
    }
    match request_rx.try_recv() {
        Ok(request) => Ok(Some(request)),
        Err(TryRecvError::Empty) => Ok(None),
        Err(TryRecvError::Disconnected) => Err(RecvError),
    }
}

/// One turn of the lane: `request`, if one waited, is served, then one step
/// of the front scan runs. Each result goes to `send`, which answers false
/// when the result channel is closed; the turn then answers false too.
fn turn(
    request: Option<BackgroundIoRequest>,
    scans: &mut FenceScans,
    send: &mut impl FnMut(BackgroundIoResult) -> bool,
) -> bool {
    if let Some(request) = request
        && !serve_request(request, scans, send)
    {
        return false;
    }
    scans.step().is_none_or(send)
}

/// Handles one request. Returns false when the result channel is closed.
fn serve_request(
    request: BackgroundIoRequest,
    scans: &mut FenceScans,
    send: &mut impl FnMut(BackgroundIoResult) -> bool,
) -> bool {
    let started_at = Instant::now();
    let send_failed = match request {
        BackgroundIoRequest::ScanMarkdownFences { buffer_id, job } => {
            scans.push(buffer_id, job);
            false
        }
        request => match handle_analysis_request(request) {
            LaneOutcome::Result(result) => !send(*result),
            LaneOutcome::HandledWithSendFailure(failed) => failed,
            LaneOutcome::Skip => return true,
        },
    };
    if !send_failed {
        capacity_metrics::record_background_io_lane(
            BackgroundIoLane::Analysis,
            started_at.elapsed(),
        );
    }
    !send_failed
}

/// Fence scans waiting for their next step, in round-robin order, and the
/// entries of their batches the UI thread has not applied yet.
#[derive(Default)]
struct FenceScans {
    jobs: VecDeque<(u64, Box<FenceScanJob>)>,
    outstanding: Arc<AtomicUsize>,
}

impl FenceScans {
    fn is_empty(&self) -> bool {
        self.jobs.is_empty()
    }

    fn push(&mut self, buffer_id: u64, job: Box<FenceScanJob>) {
        self.jobs.push_back((buffer_id, job));
    }

    /// Too many entries wait for the UI thread: no step runs.
    fn throttled(&self) -> bool {
        self.outstanding.load(Ordering::Acquire) >= MAX_OUTSTANDING_FENCE_ENTRIES
    }

    /// One step of the front job, which goes to the back unless it ended;
    /// the batch it published, if any. Nothing while throttled.
    fn step(&mut self) -> Option<BackgroundIoResult> {
        if self.throttled() {
            return None;
        }
        let (buffer_id, mut job) = self.jobs.pop_front()?;
        let started_at = Instant::now();
        let step = job.step(FENCE_SCAN_STEP_BYTES);
        capacity_metrics::record_background_io_lane(
            BackgroundIoLane::Analysis,
            started_at.elapsed(),
        );
        if !step.finished {
            self.jobs.push_back((buffer_id, job));
        }
        step.batch
            .map(|batch| BackgroundIoResult::MarkdownFencesScanned {
                buffer_id,
                outstanding: OutstandingFenceBatch::new(
                    Arc::clone(&self.outstanding),
                    batch.entries.len(),
                ),
                batch: Box::new(batch),
            })
    }
}

/// The analysis lane's turns, taken on the test's own thread from a held
/// lane's queue (`BackgroundIoDispatcher::hold_analysis_lane_for_test`), so
/// a test decides when each scan step runs and knows, when a turn returns,
/// that its work is done: no deadline, sleep or quiet period.
#[cfg(test)]
pub(crate) struct AnalysisLaneForTest {
    requests: std::sync::mpsc::Receiver<BackgroundIoRequest>,
    scans: FenceScans,
}

#[cfg(test)]
impl AnalysisLaneForTest {
    pub(crate) fn new(requests: std::sync::mpsc::Receiver<BackgroundIoRequest>) -> Self {
        Self {
            requests,
            scans: FenceScans::default(),
        }
    }

    /// One turn, the lane's own [`turn`]: a waiting request is served, then
    /// one step of the front scan. The results, in the order the lane sends
    /// them.
    pub(crate) fn turn(&mut self) -> Vec<BackgroundIoResult> {
        let mut results = Vec::new();
        let request = self.requests.try_recv().ok();
        turn(request, &mut self.scans, &mut |result| {
            results.push(result);
            true
        });
        results
    }

    /// Scans the lane still has steps to run for.
    pub(crate) fn scans(&self) -> usize {
        self.scans.jobs.len()
    }
}

/// Serves one non-scan analysis request on the calling thread, as the lane
/// would, for tests that hold the lane's queue themselves.
#[cfg(test)]
pub(crate) fn serve_analysis_request_for_test(
    request: BackgroundIoRequest,
) -> Option<BackgroundIoResult> {
    match handle_analysis_request(request) {
        LaneOutcome::Result(result) => Some(*result),
        LaneOutcome::HandledWithSendFailure(_) | LaneOutcome::Skip => None,
    }
}

fn handle_analysis_request(request: BackgroundIoRequest) -> LaneOutcome {
    match request {
        BackgroundIoRequest::RefreshTextMetadata {
            request_id,
            buffer_id,
            revision,
            snapshot,
            format,
        } => LaneOutcome::result(BackgroundIoResult::TextMetadataRefreshed {
            request_id,
            buffer_id,
            revision,
            result: refresh_text_metadata(snapshot, format).map_err(|error| error.to_string()),
        }),
        BackgroundIoRequest::RefreshEncodingCompliance {
            request_id,
            buffer_id,
            revision,
            snapshot,
            format,
            superseded,
        } => LaneOutcome::result(BackgroundIoResult::EncodingComplianceRefreshed {
            request_id,
            buffer_id,
            revision,
            result: refresh_encoding_compliance(snapshot, format, &superseded)
                .map_err(|error| error.to_string()),
        }),
        BackgroundIoRequest::CompareLines {
            buffer_id,
            revision,
            snapshot,
            baseline,
        } => {
            let compared = super::compare_lines::compare_lines(&snapshot, &baseline);
            let reloaded = matches!(baseline, LineBaseline::Reloaded(_));
            let (disk_digest, result) = match compared {
                Ok((digest, runs)) => (digest, Ok(runs)),
                Err(error) => (None, Err(error.to_string())),
            };
            LaneOutcome::result(BackgroundIoResult::LinesCompared {
                buffer_id,
                revision,
                reloaded,
                disk_digest,
                result,
            })
        }
        BackgroundIoRequest::CompareSavedText {
            buffer_id,
            snapshot,
            saved_digest,
            superseded,
        } => LaneOutcome::result(BackgroundIoResult::SavedTextCompared {
            buffer_id,
            same: holds_saved_text(&snapshot, &saved_digest, &superseded),
        }),
        BackgroundIoRequest::CountWords {
            snapshot,
            chars,
            superseded,
        } => LaneOutcome::result(BackgroundIoResult::WordsCounted {
            words: count_words(&snapshot, chars, &superseded),
        }),
        _ => LaneOutcome::Skip,
    }
}

/// `None` as soon as `superseded` is set, and for text that cannot be read.
fn count_words(
    snapshot: &DocumentSnapshot,
    chars: std::ops::Range<usize>,
    superseded: &AtomicBool,
) -> Option<usize> {
    let mut counter = crate::app::domain::word_count::WordCounter::default();
    for span in snapshot.piece_tree().try_spans_for_range(chars) {
        if superseded.load(Ordering::Acquire) {
            return None;
        }
        counter.feed(&span.ok()?.text);
    }
    Some(counter.words())
}

/// Whether the snapshot has the digest; `None` as soon as `superseded` is
/// set. A text that cannot be read is not the saved one.
fn holds_saved_text(
    snapshot: &DocumentSnapshot,
    saved_digest: &str,
    superseded: &AtomicBool,
) -> Option<bool> {
    let read = snapshot.try_content_digest_while(|| !superseded.load(Ordering::Acquire));
    match read {
        Ok(digest) => digest.map(|digest| digest == saved_digest),
        Err(_) => Some(false),
    }
}

fn refresh_text_metadata(
    snapshot: DocumentSnapshot,
    mut format: TextFormatMetadata,
) -> std::io::Result<(BufferLength, usize, TextArtifactSummary, TextFormatMetadata)> {
    let analysis = crate::app::domain::buffer::try_analyze_piece_tree_text(
        snapshot.piece_tree(),
        &mut format,
    )?;
    Ok((
        analysis.length,
        analysis.metadata.line_count,
        analysis.metadata.artifact_summary,
        format,
    ))
}

/// Whether the snapshot holds text its encoding cannot represent. Returns
/// `None` as soon as `superseded` is set (checked before each span, so a
/// check queued behind a newer one reads nothing): its answer would be for a
/// revision the buffer has already left.
fn refresh_encoding_compliance(
    snapshot: DocumentSnapshot,
    format: TextFormatMetadata,
    superseded: &AtomicBool,
) -> std::io::Result<Option<bool>> {
    let mut spans = snapshot
        .piece_tree()
        .try_spans_for_range(0..snapshot.len_chars());
    loop {
        if superseded.load(Ordering::Acquire) {
            return Ok(None);
        }
        let Some(span) = spans.next() else {
            return Ok(Some(false));
        };
        if format.has_non_compliant_characters(&span?.text) {
            return Ok(Some(true));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{refresh_encoding_compliance, refresh_text_metadata};
    use crate::app::domain::{BufferState, EncodingSource, TextDocument, TextFormatMetadata};
    use std::sync::atomic::AtomicBool;

    #[test]
    fn refresh_text_metadata_reports_lines_and_control_artifacts() {
        let buffer = BufferState::new("sample.txt".to_owned(), "one\n\u{200e}two".to_owned(), None);
        let snapshot = buffer.document_snapshot();
        let format = buffer.format;

        let (length, line_count, artifact_summary, refreshed_format) =
            refresh_text_metadata(snapshot, format).unwrap();

        assert_eq!(length.lines, 2);
        assert_eq!(length.chars, "one\n\u{200e}two".chars().count());
        assert_eq!(line_count, 2);
        assert!(artifact_summary.has_control_chars());
        assert_eq!(refreshed_format.preferred_line_ending.as_str(), "\n");
    }

    #[test]
    fn refresh_encoding_compliance_detects_unencodable_snapshot_text() {
        let document = TextDocument::new("plain 😀".to_owned());
        let snapshot = document.snapshot();
        let format = TextFormatMetadata::detected(
            "plain",
            "windows-1252".to_owned(),
            false,
            EncodingSource::Heuristic,
            false,
        );

        let current = AtomicBool::new(false);
        assert_eq!(
            refresh_encoding_compliance(snapshot.clone(), format.clone(), &current).unwrap(),
            Some(true)
        );
        let superseded = AtomicBool::new(true);
        assert_eq!(
            refresh_encoding_compliance(snapshot, format, &superseded).unwrap(),
            None
        );
    }
}
