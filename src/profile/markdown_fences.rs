//! Measures the Markdown fence index on a large store-backed file: the
//! background build on the analysis lane, its steps, its memory, the cost of
//! applying an edit, and editor frames while the build runs.
mod dense;
pub use dense::{DenseFenceProfile, run_dense_fence_profile};

use super::editor_frames::{EditorFrameHarness, EditorFrameInteraction, FrameLatencySummary};
use super::render::{profile_app, store_backed_buffer_from_path};
use super::support::{install_profile_tab, unique_profile_session_root};
use crate::ScratchpadApp;
use crate::app::domain::markdown::{
    EditedSpan, FenceEdit, FenceIndex, FenceIndexStatus, FenceScanStats,
};
use crate::app::domain::{BufferId, TextDocument, WorkspaceTab};
use crate::app::memory_budget;
use serde::Serialize;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

/// One 8 KiB-ish block of realistic Markdown with four fence lines: a
/// backtick fence, and a tilde fence holding a backtick line that does not
/// close it.
fn fixture_block() -> String {
    let mut block = String::from("# Section heading\n\n");
    for line in 0..96 {
        block.push_str(&format!(
            "Paragraph line {line} of ordinary prose, long enough to wrap in a narrow pane, with `code`.\n"
        ));
    }
    block.push_str("\n| Column | Value |\n|---|---:|\n");
    for row in 0..10 {
        block.push_str(&format!("| row {row} | {} |\n", row * 7));
    }
    block.push_str("\n```rust\n");
    for line in 0..10 {
        block.push_str(&format!("fn item_{line}() -> usize {{ {line} }}\n"));
    }
    block.push_str("```\n\n~~~text\n```\nnot a closer\n~~~\n\n");
    block
}

const BLOCK_ENTRIES: usize = 4;

struct Fixture {
    lines: usize,
    entries: usize,
    bytes: usize,
}

fn write_fixture(path: &Path, target_bytes: usize) -> Fixture {
    let block = fixture_block();
    let block_lines = block.matches('\n').count();
    let blocks = target_bytes.div_ceil(block.len()).max(1);
    let mut file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    for _ in 0..blocks {
        file.write_all(block.as_bytes()).unwrap();
    }
    file.flush().unwrap();
    Fixture {
        lines: blocks * block_lines + 1,
        entries: blocks * BLOCK_ENTRIES,
        bytes: blocks * block.len(),
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct FenceBuildMeasurement {
    pub(crate) wall_ms: f64,
    pub(crate) steps: u64,
    pub(crate) bytes_read: u64,
    pub(crate) lines: u64,
    pub(crate) lane_busy_ms: f64,
    pub(crate) mean_step_ms: f64,
    pub(crate) max_step_ms: f64,
    pub(crate) max_step_bytes: u64,
    pub(crate) throughput_mib_s: f64,
    pub(crate) store_reads: u64,
    pub(crate) completed: bool,
    pub(crate) lines_known: usize,
}

impl FenceBuildMeasurement {
    fn new(wall: Duration, app: &ScratchpadApp, buffer_id: BufferId, reads_before: u64) -> Self {
        let index = app.markdown_fence_index(buffer_id).unwrap();
        let reads = store_reads(app) - reads_before;
        Self::from_stats(wall, index.scan_stats(), reads, index)
    }

    fn from_stats(
        wall: Duration,
        stats: FenceScanStats,
        store_reads: u64,
        index: &FenceIndex,
    ) -> Self {
        let wall_ms = wall.as_secs_f64() * 1e3;
        Self {
            completed: index.status() == FenceIndexStatus::Complete,
            lines_known: index.frontier(),
            wall_ms,
            steps: stats.steps,
            bytes_read: stats.bytes,
            lines: stats.lines,
            lane_busy_ms: stats.total_step_ns as f64 / 1e6,
            mean_step_ms: stats.total_step_ns as f64 / 1e6 / stats.steps.max(1) as f64,
            max_step_ms: stats.max_step_ns as f64 / 1e6,
            max_step_bytes: stats.max_step_bytes,
            throughput_mib_s: stats.bytes as f64 / (1024.0 * 1024.0) / (wall_ms / 1e3),
            store_reads,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct EditCostMeasurement {
    pub(crate) entries: usize,
    pub(crate) samples: usize,
    /// Classifying the edited lines (`FenceEdit::after_edit`, with its reads).
    pub(crate) classify_p50_us: f64,
    pub(crate) classify_max_us: f64,
    /// Applying the edit to the index.
    pub(crate) apply_p50_us: f64,
    pub(crate) apply_p99_us: f64,
    pub(crate) apply_max_us: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct MarkdownFenceProfile {
    pub(crate) document_bytes: usize,
    pub(crate) document_lines: usize,
    pub(crate) import_ms: f64,
    /// One fallible read of the whole file, as an encoding check makes for an
    /// encoding that cannot hold any text.
    pub(crate) full_file_read_ms: f64,
    pub(crate) entries: usize,
    pub(crate) index_bytes: usize,
    pub(crate) budget_peak_bytes: u64,
    pub(crate) build: FenceBuildMeasurement,
    /// Typing frames during a build started on an idle lane, capped at
    /// `TYPING_BUILD_FRAMES`; it counts steps from the build's start.
    pub(crate) rebuild_during_typing: FenceBuildMeasurement,
    /// From the last typed frame until the encoding status is current for
    /// the latest revision and the analysis lane is idle, with the status
    /// bar's per-frame request repeated as idle frames would. The file is
    /// UTF-8, which needs no check, so this is what else typing queued.
    pub(crate) typing_queue_drain_ms: f64,
    pub(crate) shift_edit_at_top: EditCostMeasurement,
    /// UI-thread cost of an edit that adds a fence at the top: classify,
    /// apply, snapshot and queue the resumed scan.
    pub(crate) marker_edit_ui_us: f64,
    /// Lane time to rescan the whole file after that edit.
    pub(crate) marker_edit_rescan: FenceBuildMeasurement,
    pub(crate) frames_scroll_idle: FrameLatencySummary,
    pub(crate) frames_scroll_while_building: FrameLatencySummary,
    pub(crate) frames_typing_idle: FrameLatencySummary,
    pub(crate) frames_typing_while_building: FrameLatencySummary,
    /// The pathological case: every line a fence, until the budget stops it.
    pub(crate) saturated_entries: usize,
    pub(crate) saturated_index_bytes: usize,
    pub(crate) saturated_status: String,
    pub(crate) shift_edit_at_saturation: EditCostMeasurement,
}

const IDLE_FRAMES: usize = 1_200;
const EDIT_SAMPLES: usize = 400;
/// Typing during a build stops after this many frames.
const TYPING_BUILD_FRAMES: usize = 3_000;

/// Builds the index over a store-backed Markdown file of about
/// `document_bytes`, measuring as it goes. Panics if the index does not
/// match the fixture.
#[must_use]
pub fn run_markdown_fence_index_profile(document_bytes: usize) -> MarkdownFenceProfile {
    let session_root = unique_profile_session_root("markdown-fences");
    std::fs::create_dir_all(&session_root).unwrap();
    let path = session_root.join("fence-fixture.md");
    let fixture = write_fixture(&path, document_bytes);
    let mut app = profile_app(&session_root);
    let import_started = Instant::now();
    let buffer = store_backed_buffer_from_path(&app, &path);
    let import_ms = import_started.elapsed().as_secs_f64() * 1e3;
    let buffer_id = buffer.id;
    install_profile_tab(&mut app, WorkspaceTab::new(buffer), |_| ());
    let mut harness =
        EditorFrameHarness::from_app(app, session_root, EditorFrameInteraction::Scroll);
    harness.warm_up(36);
    let full_file_read_ms = time_full_read(harness.app(), buffer_id);
    let frames_scroll_idle = frames(&mut harness, EditorFrameInteraction::Scroll, IDLE_FRAMES);

    memory_budget::reset();
    wait_for_idle_lane(harness.app_mut());
    let (build, frames_scroll_while_building, _) = build_with_frames(
        &mut harness,
        buffer_id,
        EditorFrameInteraction::Scroll,
        usize::MAX,
    );
    let index = harness.app().markdown_fence_index(buffer_id).unwrap();
    assert_eq!(index.status(), FenceIndexStatus::Complete);
    assert_eq!(index.frontier(), fixture.lines);
    assert_eq!(index.entry_count(), fixture.entries);
    let (entries, index_bytes) = (index.entry_count(), index.charged_bytes());
    let budget_peak_bytes = memory_budget::snapshot().markdown_fence_index_peak_bytes;

    let app = harness.app_mut();
    let shift_edit_at_top = shift_edit_costs(app, buffer_id);
    let (marker_edit_ui_us, marker_edit_rescan) = marker_edit_cost(app, buffer_id);
    switch_markdown(app, buffer_id, false);

    // Typing last. Each typed edit reaches the index through the document's
    // edit log while the scan runs.
    let frames_typing_idle = frames(&mut harness, EditorFrameInteraction::Typing, IDLE_FRAMES);
    let typing_queue_drain_ms = drain_after_typing(harness.app_mut(), buffer_id);
    assert!(switch_markdown(harness.app_mut(), buffer_id, true));
    let first_batch = Instant::now();
    while harness
        .app()
        .markdown_fence_index(buffer_id)
        .unwrap()
        .frontier()
        == 0
    {
        harness.app_mut().drain_background_io_results();
        assert!(first_batch.elapsed() < Duration::from_secs(60));
    }
    let (rebuild_during_typing, frames_typing_while_building, _) = build_with_frames(
        &mut harness,
        buffer_id,
        EditorFrameInteraction::Typing,
        TYPING_BUILD_FRAMES,
    );
    switch_markdown(harness.app_mut(), buffer_id, false);

    let saturated = saturated_index();
    MarkdownFenceProfile {
        document_bytes: fixture.bytes,
        document_lines: fixture.lines,
        import_ms,
        full_file_read_ms,
        entries,
        index_bytes,
        budget_peak_bytes,
        build,
        rebuild_during_typing,
        typing_queue_drain_ms,
        shift_edit_at_top,
        marker_edit_ui_us,
        marker_edit_rescan,
        frames_scroll_idle,
        frames_scroll_while_building,
        frames_typing_idle,
        frames_typing_while_building,
        saturated_entries: saturated.0,
        saturated_index_bytes: saturated.1,
        saturated_status: saturated.2,
        shift_edit_at_saturation: saturated.3,
    }
}

fn frames(
    harness: &mut EditorFrameHarness,
    interaction: EditorFrameInteraction,
    count: usize,
) -> FrameLatencySummary {
    harness.set_interaction(interaction);
    // A multiple of the 12-step typing script, so typing leaves the text as it was.
    harness.warm_up(36);
    let samples: Vec<u128> = (0..count).map(|_| harness.run_frame().elapsed_ns).collect();
    FrameLatencySummary::from_samples(&samples)
}

/// Switches Markdown on (starting the index; false if the lane could not take
/// the scan yet) or off (dropping it), as the tab menu does. The flag keeps
/// the editor frames from dropping or restarting the index on their own.
fn switch_markdown(app: &mut ScratchpadApp, buffer_id: BufferId, on: bool) -> bool {
    if let Some(buffer) = app
        .tab_manager
        .tabs
        .as_mut_slice()
        .iter_mut()
        .find_map(|tab| tab.buffer_by_id_mut(buffer_id))
    {
        buffer.markdown = on;
    }
    if on {
        app.start_markdown_fence_index(buffer_id)
    } else {
        app.cancel_markdown_fence_index(buffer_id);
        true
    }
}

/// One fallible pass over the whole document, as the encoding check of a
/// file in a legacy encoding makes.
fn time_full_read(app: &ScratchpadApp, buffer_id: BufferId) -> f64 {
    let snapshot = app
        .tab_manager
        .buffer_by_id(buffer_id)
        .unwrap()
        .document_snapshot();
    let started = Instant::now();
    let mut bytes = 0;
    for span in snapshot
        .piece_tree()
        .try_spans_for_range(0..snapshot.len_chars())
    {
        bytes += std::hint::black_box(span.unwrap().text.len());
    }
    assert_eq!(bytes, snapshot.len_bytes());
    started.elapsed().as_secs_f64() * 1e3
}

fn store_reads(app: &ScratchpadApp) -> u64 {
    app.state
        .persistence
        .session_store
        .chunk_store_handle()
        .map_or(0, |store| store.epoch().read_count())
}

fn status(app: &ScratchpadApp, buffer_id: BufferId) -> Option<FenceIndexStatus> {
    app.markdown_fence_index(buffer_id).map(FenceIndex::status)
}

/// Complete, or stopped for good (read failure, memory budget).
fn settled(app: &ScratchpadApp, buffer_id: BufferId) -> bool {
    matches!(
        status(app, buffer_id),
        Some(
            FenceIndexStatus::Complete
                | FenceIndexStatus::ReadFailed
                | FenceIndexStatus::OverBudget
        )
    )
}

/// Starts a build, retrying each frame while the lane's queue is full, and
/// runs editor frames until it settles or `max_frames` have run. Returns
/// the build, the frames, and how long the start waited for the queue.
fn build_with_frames(
    harness: &mut EditorFrameHarness,
    buffer_id: BufferId,
    interaction: EditorFrameInteraction,
    max_frames: usize,
) -> (FenceBuildMeasurement, FrameLatencySummary, f64) {
    harness.set_interaction(interaction);
    let reads = store_reads(harness.app());
    let started = Instant::now();
    let mut start_wait = None;
    let mut samples = Vec::new();
    while !settled(harness.app(), buffer_id) && samples.len() < max_frames {
        if start_wait.is_none() && switch_markdown(harness.app_mut(), buffer_id, true) {
            start_wait = Some(started.elapsed());
        }
        samples.push(harness.run_frame().elapsed_ns);
        assert!(
            started.elapsed() < Duration::from_secs(600),
            "build did not settle"
        );
    }
    let wall = started.elapsed() - start_wait.unwrap_or_default();
    let app = harness.app();
    (
        FenceBuildMeasurement::new(wall, app, buffer_id, reads),
        FrameLatencySummary::from_samples(&samples),
        start_wait.unwrap_or(started.elapsed()).as_secs_f64() * 1e3,
    )
}

/// Runs what idle frames do for the encoding status (the status bar asks for
/// a check of the active buffer every frame) until the status is current and
/// the lane is idle. Returns the time taken in milliseconds.
fn drain_after_typing(app: &mut ScratchpadApp, buffer_id: BufferId) -> f64 {
    let started = Instant::now();
    loop {
        app.queue_active_buffer_encoding_compliance_refresh();
        wait_for_idle_lane(app);
        let current = app
            .tab_manager
            .buffer_by_id(buffer_id)
            .is_some_and(|buffer| !buffer.encoding_compliance_refresh_needed());
        if current {
            return started.elapsed().as_secs_f64() * 1e3;
        }
    }
}

/// Analysis requests queued by earlier frames finish first; a build is
/// started the way a user would switch Markdown on, with the lane idle.
fn wait_for_idle_lane(app: &mut ScratchpadApp) {
    assert!(app.wait_for_background_io_idle_timeout(Duration::from_secs(600)));
}

fn pump_until_settled(app: &mut ScratchpadApp, buffer_id: BufferId) -> Duration {
    let started = Instant::now();
    while !settled(app, buffer_id) {
        app.drain_background_io_results();
        std::thread::sleep(Duration::from_micros(200));
        assert!(
            started.elapsed() < Duration::from_secs(600),
            "build did not settle"
        );
    }
    started.elapsed()
}

/// Inserts and removes one character on line 1, so every fence entry after
/// it shifts (by zero lines: the edit adds no line, but the index still
/// rewrites nothing else). Then the same with a line break, which shifts
/// every entry by one line.
fn shift_edit_costs(app: &mut ScratchpadApp, buffer_id: BufferId) -> EditCostMeasurement {
    let mut classify = Vec::with_capacity(EDIT_SAMPLES);
    let mut apply = Vec::with_capacity(EDIT_SAMPLES);
    for sample in 0..EDIT_SAMPLES {
        let insert = sample % 2 == 0;
        let at = 20; // inside line 2 ("Paragraph line 0 ...")
        edit_document(app, buffer_id, at, insert, "\n", &mut classify);
        let started = Instant::now();
        app.sync_markdown_fence_edits(buffer_id);
        apply.push(started.elapsed().as_nanos());
        assert_eq!(status(app, buffer_id), Some(FenceIndexStatus::Complete));
    }
    edit_summary(
        app.markdown_fence_index(buffer_id).unwrap(),
        &classify,
        &apply,
    )
}

/// Inserts (or removes) `text` at `at` in the buffer, which logs the edit for
/// the index, and times classifying it once more on its own.
fn edit_document(
    app: &mut ScratchpadApp,
    buffer_id: BufferId,
    at: usize,
    insert: bool,
    text: &str,
    classify: &mut Vec<u128>,
) {
    let buffer = app
        .tab_manager
        .tabs
        .as_mut_slice()
        .iter_mut()
        .find_map(|tab| tab.buffer_by_id_mut(buffer_id))
        .unwrap();
    let document: &mut TextDocument = buffer.document_mut();
    let chars = text.chars().count();
    if insert {
        document.insert_direct(at, text);
    } else {
        document.delete_char_range_direct(at..at + chars);
    }
    let started = Instant::now();
    let edit = FenceEdit::after_edit(
        document.piece_tree(),
        EditedSpan {
            start_char: at,
            removed_text: Some(if insert { "" } else { text }),
            inserted_text: if insert { text } else { "" },
        },
    );
    classify.push(started.elapsed().as_nanos());
    std::hint::black_box(edit);
}

fn marker_edit_cost(app: &mut ScratchpadApp, buffer_id: BufferId) -> (f64, FenceBuildMeasurement) {
    let mut classify = Vec::new();
    let started = Instant::now();
    edit_document(app, buffer_id, 0, true, "```\n", &mut classify);
    app.sync_markdown_fence_edits(buffer_id);
    let ui_us = started.elapsed().as_secs_f64() * 1e6;
    assert_eq!(status(app, buffer_id), Some(FenceIndexStatus::Scanning));
    let before = app.markdown_fence_index(buffer_id).unwrap().scan_stats();
    let reads = store_reads(app);
    let wall = pump_until_settled(app, buffer_id);
    let mut stats = app.markdown_fence_index(buffer_id).unwrap().scan_stats();
    stats.steps -= before.steps;
    stats.bytes -= before.bytes;
    stats.lines -= before.lines;
    stats.total_step_ns -= before.total_step_ns;
    let index = app.markdown_fence_index(buffer_id).unwrap();
    let rescan = FenceBuildMeasurement::from_stats(wall, stats, store_reads(app) - reads, index);
    edit_document(app, buffer_id, 0, false, "```\n", &mut classify);
    app.sync_markdown_fence_edits(buffer_id);
    pump_until_settled(app, buffer_id);
    (ui_us, rescan)
}

fn edit_summary(index: &FenceIndex, classify: &[u128], apply: &[u128]) -> EditCostMeasurement {
    let percentile = |samples: &[u128], p: f64| {
        let mut sorted = samples.to_vec();
        sorted.sort_unstable();
        let rank = ((p * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len());
        sorted[rank - 1] as f64 / 1e3
    };
    EditCostMeasurement {
        entries: index.entry_count(),
        samples: apply.len(),
        classify_p50_us: percentile(classify, 0.5),
        classify_max_us: percentile(classify, 1.0),
        apply_p50_us: percentile(apply, 0.5),
        apply_p99_us: percentile(apply, 0.99),
        apply_max_us: percentile(apply, 1.0),
    }
}

/// Every line a fence line: the index stops at the memory budget. Returns
/// entries, charged bytes, status, and the cost of a shift edit at line 0.
fn saturated_index() -> (usize, usize, String, EditCostMeasurement) {
    let lines = usize::try_from(memory_budget::MARKDOWN_FENCE_INDEX_BUDGET_BYTES).unwrap() / 8;
    let mut document = TextDocument::new("```\n".repeat(lines));
    let mut index = FenceIndex::new();
    scan_on_this_thread(&mut index, &document);
    let mut classify = Vec::new();
    let mut apply = Vec::new();
    for sample in 0..EDIT_SAMPLES {
        shift_edit_at_top(
            &mut document,
            &mut index,
            sample % 2 == 0,
            &mut classify,
            &mut apply,
        );
    }
    (
        index.entry_count(),
        index.charged_bytes(),
        format!("{:?}", index.status()),
        edit_summary(&index, &classify, &apply),
    )
}

/// Runs a full scan of `document` on this thread, admitting every batch.
fn scan_on_this_thread(index: &mut FenceIndex, document: &TextDocument) {
    let mut job = index.begin_scan(1, document.snapshot());
    loop {
        let step = job.step(crate::app::domain::markdown::FENCE_SCAN_STEP_BYTES);
        if let Some(batch) = step.batch {
            index.apply_batch(batch);
        }
        if step.finished {
            break;
        }
    }
}

/// Inserts (or removes) a line at the top, then times classifying the edit
/// and applying it to the index, separately.
#[inline]
fn shift_edit_at_top(
    document: &mut TextDocument,
    index: &mut FenceIndex,
    insert: bool,
    classify: &mut Vec<u128>,
    apply: &mut Vec<u128>,
) {
    let text = "x\n";
    if insert {
        document.insert_direct(0, text);
    } else {
        document.delete_char_range_direct(0..2);
    }
    let started = Instant::now();
    let edit = FenceEdit::after_edit(
        document.piece_tree(),
        EditedSpan {
            start_char: 0,
            removed_text: Some(if insert { "" } else { text }),
            inserted_text: if insert { text } else { "" },
        },
    );
    classify.push(started.elapsed().as_nanos());
    let started = Instant::now();
    index.apply_edit(&edit);
    apply.push(started.elapsed().as_nanos());
}
