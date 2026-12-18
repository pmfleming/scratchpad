//! The fence index over the densest Markdown there is: every line a fence
//! line, so a scan step finds an entry per four bytes. Measures how many
//! entries each batch carries, what admitting one batch costs the UI
//! thread, and editor frames while such a document's index is built.
use super::super::editor_frames::{
    EditorFrameHarness, EditorFrameInteraction, FrameLatencySummary,
};
use super::super::render::{profile_app, store_backed_buffer_from_path};
use super::super::support::{install_profile_tab, unique_profile_session_root};
use super::{FenceBuildMeasurement, build_with_frames, frames, wait_for_idle_lane};
use crate::app::domain::markdown::{FENCE_SCAN_STEP_BYTES, FenceIndex, FenceIndexStatus};
use crate::app::domain::{TextDocument, WorkspaceTab};
use crate::app::memory_budget;
use serde::Serialize;
use std::time::Instant;

/// 2 MiB of fence lines: 524,288 entries, inside the index's memory budget.
const DENSE_BYTES: usize = 2 * 1024 * 1024;
const LINE: &str = "```\n";
const IDLE_FRAMES: usize = 600;

#[derive(Clone, Debug, Serialize)]
pub struct DenseFenceProfile {
    pub(crate) document_bytes: usize,
    pub(crate) entries: usize,
    pub(crate) batches: usize,
    pub(crate) max_batch_entries: usize,
    /// UI-thread time to admit one batch into the index (`apply_batch`).
    pub(crate) admit_p50_us: f64,
    pub(crate) admit_max_us: f64,
    pub(crate) build: FenceBuildMeasurement,
    pub(crate) frames_scroll_idle: FrameLatencySummary,
    pub(crate) frames_scroll_while_building: FrameLatencySummary,
}

/// Builds the index over 2 MiB of fence lines twice: step by step on this
/// thread, timing each batch's admission, then through the app's analysis
/// lane on a store-backed file while editor frames scroll.
#[must_use]
pub fn run_dense_fence_profile() -> DenseFenceProfile {
    let text = LINE.repeat(DENSE_BYTES / LINE.len());
    let (entries, batch_entries, admit) = admit_batches(&text);
    let session_root = unique_profile_session_root("markdown-dense-fences");
    std::fs::create_dir_all(&session_root).unwrap();
    let path = session_root.join("dense.md");
    std::fs::write(&path, &text).unwrap();
    let mut app = profile_app(&session_root);
    let buffer = store_backed_buffer_from_path(&app, &path);
    let buffer_id = buffer.id;
    install_profile_tab(&mut app, WorkspaceTab::new(buffer), |_| ());
    let mut harness =
        EditorFrameHarness::from_app(app, session_root, EditorFrameInteraction::Scroll);
    harness.warm_up(36);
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
    assert_eq!(index.entry_count(), entries);
    let mut sorted = admit.clone();
    sorted.sort_unstable();
    DenseFenceProfile {
        document_bytes: text.len(),
        entries,
        batches: batch_entries.len(),
        max_batch_entries: batch_entries.iter().copied().max().unwrap_or(0),
        admit_p50_us: sorted[sorted.len() / 2] as f64 / 1e3,
        admit_max_us: sorted.last().copied().unwrap_or(0) as f64 / 1e3,
        build,
        frames_scroll_idle,
        frames_scroll_while_building,
    }
}

/// Scans `text` step by step on this thread. Returns the index's entries,
/// each batch's entries, and each batch's admission time in nanoseconds.
fn admit_batches(text: &str) -> (usize, Vec<usize>, Vec<u128>) {
    let document = TextDocument::new(text.to_owned());
    let mut index = FenceIndex::new();
    let mut job = index.begin_scan(1, document.snapshot());
    let (mut sizes, mut admit) = (Vec::new(), Vec::new());
    loop {
        let step = job.step(FENCE_SCAN_STEP_BYTES);
        if let Some(batch) = step.batch {
            sizes.push(batch.entries.len());
            let started = Instant::now();
            assert!(index.apply_batch(batch));
            admit.push(started.elapsed().as_nanos());
        }
        if step.finished {
            break;
        }
    }
    assert_eq!(index.status(), FenceIndexStatus::Complete);
    (index.entry_count(), sizes, admit)
}
