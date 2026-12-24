use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::Serialize;

mod background_io;
mod frame;
mod markdown;
mod preparation;
pub(crate) use preparation::{PreparationPhase, preparation_metrics, record_preparation};

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use markdown::record_markdown_parse;
#[cfg(test)]
pub(crate) use test_support::{
    MetricsTestGuard, layout_cache_misses_here, markdown_work_guard, metrics_test_guard,
};

pub(crate) use background_io::{
    BackgroundIoLane, record_background_io_lane, record_background_io_queue_depth,
    record_background_io_saturation,
};
pub use frame::{FramePhase, FramePhaseMetricsSnapshot, record_frame, record_frame_phase};
pub(crate) use markdown::{
    record_markdown_cell_width_measurement, record_markdown_fence_index_build,
    record_markdown_parse_lines, record_markdown_read_beyond_slice,
    record_markdown_table_locator_call,
};

const FRAME_HISTOGRAM_BUCKETS: usize = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CapacityMetricsSnapshot {
    pub(crate) full_text_flatten_count: u64,
    pub(crate) full_text_flatten_bytes: u64,
    pub(crate) range_flatten_count: u64,
    pub(crate) range_flatten_bytes: u64,
    pub(crate) layout_job_count: u64,
    pub(crate) layout_input_bytes: u64,
    pub(crate) layout_time_ns: u64,
    pub layout_cache_hit_count: u64,
    pub layout_cache_miss_count: u64,
    pub(crate) search_request_count: u64,
    pub(crate) search_result_groups_rendered: u64,
    pub(crate) search_result_groups_skipped: u64,
    pub(crate) search_target_count: u64,
    pub(crate) search_chunk_count: u64,
    pub(crate) search_intra_buffer_max_workers: u64,
    pub(crate) search_worker_active_ns: u64,
    pub(crate) search_max_queue_depth: u64,
    pub(crate) background_io_path_requests: u64,
    pub(crate) background_io_path_active_ns: u64,
    pub(crate) background_io_path_max_queue_depth: u64,
    pub(crate) background_io_session_requests: u64,
    pub(crate) background_io_session_active_ns: u64,
    pub(crate) background_io_session_max_queue_depth: u64,
    pub(crate) background_io_analysis_requests: u64,
    pub(crate) background_io_analysis_active_ns: u64,
    pub(crate) background_io_analysis_max_queue_depth: u64,
    pub(crate) background_io_path_saturation_count: u64,
    pub(crate) background_io_session_saturation_count: u64,
    pub(crate) background_io_analysis_saturation_count: u64,
    pub frame_count: u64,
    pub(crate) frame_time_total_ns: u64,
    pub frame_time_max_ns: u64,
    pub frame_time_bucket_width_ns: u64,
    pub frame_time_bucket_counts: [u64; FRAME_HISTOGRAM_BUCKETS],
    pub(crate) frame_prepare_total_ns: u64,
    pub(crate) frame_prepare_max_ns: u64,
    pub(crate) frame_background_poll_total_ns: u64,
    pub(crate) frame_background_poll_max_ns: u64,
    pub(crate) frame_paint_total_ns: u64,
    pub(crate) frame_paint_max_ns: u64,
    pub(crate) frame_chrome_total_ns: u64,
    pub(crate) frame_chrome_max_ns: u64,
    pub(crate) frame_active_surface_total_ns: u64,
    pub(crate) frame_active_surface_max_ns: u64,
    pub(crate) frame_gutter_total_ns: u64,
    pub(crate) frame_gutter_max_ns: u64,
    pub(crate) frame_scroll_total_ns: u64,
    pub(crate) frame_scroll_max_ns: u64,
    pub(crate) frame_dialogs_total_ns: u64,
    pub(crate) frame_dialogs_max_ns: u64,
    pub(crate) frame_shortcuts_total_ns: u64,
    pub(crate) frame_shortcuts_max_ns: u64,
    pub(crate) frame_finish_total_ns: u64,
    pub(crate) frame_finish_max_ns: u64,
    pub(crate) markdown_parse_count: u64,
    pub(crate) markdown_cell_width_measurement_count: u64,
    pub(crate) markdown_fence_index_build_count: u64,
    pub(crate) markdown_table_locator_call_count: u64,
    pub(crate) markdown_read_beyond_slice_count: u64,
    pub(crate) markdown_read_beyond_slice_bytes: u64,
}

static FULL_TEXT_FLATTEN_COUNT: AtomicU64 = AtomicU64::new(0);
static FULL_TEXT_FLATTEN_BYTES: AtomicU64 = AtomicU64::new(0);
static RANGE_FLATTEN_COUNT: AtomicU64 = AtomicU64::new(0);
static RANGE_FLATTEN_BYTES: AtomicU64 = AtomicU64::new(0);
static LAYOUT_JOB_COUNT: AtomicU64 = AtomicU64::new(0);
static LAYOUT_INPUT_BYTES: AtomicU64 = AtomicU64::new(0);
static LAYOUT_TIME_NS: AtomicU64 = AtomicU64::new(0);
static SEARCH_REQUEST_COUNT: AtomicU64 = AtomicU64::new(0);
static SEARCH_RESULT_GROUPS_RENDERED: AtomicU64 = AtomicU64::new(0);
static SEARCH_RESULT_GROUPS_SKIPPED: AtomicU64 = AtomicU64::new(0);
static SEARCH_TARGET_COUNT: AtomicU64 = AtomicU64::new(0);
static SEARCH_CHUNK_COUNT: AtomicU64 = AtomicU64::new(0);
static SEARCH_INTRA_BUFFER_MAX_WORKERS: AtomicU64 = AtomicU64::new(0);
static SEARCH_WORKER_ACTIVE_NS: AtomicU64 = AtomicU64::new(0);
static SEARCH_MAX_QUEUE_DEPTH: AtomicU64 = AtomicU64::new(0);
static LAYOUT_CACHE_HIT_COUNT: AtomicU64 = AtomicU64::new(0);
static LAYOUT_CACHE_MISS_COUNT: AtomicU64 = AtomicU64::new(0);

/// Every scalar counter above, for resetting between measurements.
static SCALAR_COUNTERS: &[&AtomicU64] = &[
    &FULL_TEXT_FLATTEN_COUNT,
    &FULL_TEXT_FLATTEN_BYTES,
    &RANGE_FLATTEN_COUNT,
    &RANGE_FLATTEN_BYTES,
    &LAYOUT_JOB_COUNT,
    &LAYOUT_INPUT_BYTES,
    &LAYOUT_TIME_NS,
    &SEARCH_REQUEST_COUNT,
    &SEARCH_RESULT_GROUPS_RENDERED,
    &SEARCH_RESULT_GROUPS_SKIPPED,
    &SEARCH_TARGET_COUNT,
    &SEARCH_CHUNK_COUNT,
    &SEARCH_INTRA_BUFFER_MAX_WORKERS,
    &SEARCH_WORKER_ACTIVE_NS,
    &SEARCH_MAX_QUEUE_DEPTH,
    &LAYOUT_CACHE_HIT_COUNT,
    &LAYOUT_CACHE_MISS_COUNT,
];

pub fn reset_capacity_metrics() {
    #[cfg(test)]
    {
        test_support::check_test_holds_lock();
        test_support::check_test_may_read_counters();
    }
    SCALAR_COUNTERS.iter().copied().for_each(reset_counter);
    background_io::reset();
    frame::reset();
    markdown::reset();
}

#[must_use]
pub fn capacity_metrics_snapshot() -> CapacityMetricsSnapshot {
    #[cfg(test)]
    test_support::check_test_may_read_counters();
    let background_io = background_io::snapshot();
    let frame = frame::snapshot();
    let markdown = markdown::snapshot();

    CapacityMetricsSnapshot {
        full_text_flatten_count: load_counter(&FULL_TEXT_FLATTEN_COUNT),
        full_text_flatten_bytes: load_counter(&FULL_TEXT_FLATTEN_BYTES),
        range_flatten_count: load_counter(&RANGE_FLATTEN_COUNT),
        range_flatten_bytes: load_counter(&RANGE_FLATTEN_BYTES),
        layout_job_count: load_counter(&LAYOUT_JOB_COUNT),
        layout_input_bytes: load_counter(&LAYOUT_INPUT_BYTES),
        layout_time_ns: load_counter(&LAYOUT_TIME_NS),
        search_request_count: load_counter(&SEARCH_REQUEST_COUNT),
        search_result_groups_rendered: load_counter(&SEARCH_RESULT_GROUPS_RENDERED),
        search_result_groups_skipped: load_counter(&SEARCH_RESULT_GROUPS_SKIPPED),
        search_target_count: load_counter(&SEARCH_TARGET_COUNT),
        search_chunk_count: load_counter(&SEARCH_CHUNK_COUNT),
        search_intra_buffer_max_workers: load_counter(&SEARCH_INTRA_BUFFER_MAX_WORKERS),
        search_worker_active_ns: load_counter(&SEARCH_WORKER_ACTIVE_NS),
        search_max_queue_depth: load_counter(&SEARCH_MAX_QUEUE_DEPTH),
        background_io_path_requests: background_io.path.requests,
        background_io_path_active_ns: background_io.path.active_ns,
        background_io_path_max_queue_depth: background_io.path.max_queue_depth,
        background_io_session_requests: background_io.session.requests,
        background_io_session_active_ns: background_io.session.active_ns,
        background_io_session_max_queue_depth: background_io.session.max_queue_depth,
        background_io_analysis_requests: background_io.analysis.requests,
        background_io_analysis_active_ns: background_io.analysis.active_ns,
        background_io_analysis_max_queue_depth: background_io.analysis.max_queue_depth,
        background_io_path_saturation_count: background_io.path.saturation_count,
        background_io_session_saturation_count: background_io.session.saturation_count,
        background_io_analysis_saturation_count: background_io.analysis.saturation_count,
        layout_cache_hit_count: load_counter(&LAYOUT_CACHE_HIT_COUNT),
        layout_cache_miss_count: load_counter(&LAYOUT_CACHE_MISS_COUNT),
        frame_count: frame.count,
        frame_time_total_ns: frame.total_ns,
        frame_time_max_ns: frame.max_ns,
        frame_time_bucket_width_ns: frame.bucket_width_ns,
        frame_time_bucket_counts: frame.bucket_counts,
        frame_prepare_total_ns: frame.prepare.total_ns,
        frame_prepare_max_ns: frame.prepare.max_ns,
        frame_background_poll_total_ns: frame.background_poll.total_ns,
        frame_background_poll_max_ns: frame.background_poll.max_ns,
        frame_paint_total_ns: frame.paint.total_ns,
        frame_paint_max_ns: frame.paint.max_ns,
        frame_chrome_total_ns: frame.chrome.total_ns,
        frame_chrome_max_ns: frame.chrome.max_ns,
        frame_active_surface_total_ns: frame.active_surface.total_ns,
        frame_active_surface_max_ns: frame.active_surface.max_ns,
        frame_gutter_total_ns: frame.gutter.total_ns,
        frame_gutter_max_ns: frame.gutter.max_ns,
        frame_scroll_total_ns: frame.scroll.total_ns,
        frame_scroll_max_ns: frame.scroll.max_ns,
        frame_dialogs_total_ns: frame.dialogs.total_ns,
        frame_dialogs_max_ns: frame.dialogs.max_ns,
        frame_shortcuts_total_ns: frame.shortcuts.total_ns,
        frame_shortcuts_max_ns: frame.shortcuts.max_ns,
        frame_finish_total_ns: frame.finish.total_ns,
        frame_finish_max_ns: frame.finish.max_ns,
        markdown_parse_count: markdown.parse_count,
        markdown_cell_width_measurement_count: markdown.cell_width_measurement_count,
        markdown_fence_index_build_count: markdown.fence_index_build_count,
        markdown_table_locator_call_count: markdown.table_locator_call_count,
        markdown_read_beyond_slice_count: markdown.read_beyond_slice_count,
        markdown_read_beyond_slice_bytes: markdown.read_beyond_slice_bytes,
    }
}

pub(crate) fn record_full_text_flatten(bytes: usize) {
    FULL_TEXT_FLATTEN_COUNT.fetch_add(1, Ordering::Relaxed);
    FULL_TEXT_FLATTEN_BYTES.fetch_add(saturating_u64(bytes), Ordering::Relaxed);
}

pub(crate) fn record_range_flatten(bytes: usize) {
    RANGE_FLATTEN_COUNT.fetch_add(1, Ordering::Relaxed);
    RANGE_FLATTEN_BYTES.fetch_add(saturating_u64(bytes), Ordering::Relaxed);
}

pub(crate) fn record_layout_job(input_bytes: usize, elapsed: Duration) {
    LAYOUT_JOB_COUNT.fetch_add(1, Ordering::Relaxed);
    LAYOUT_INPUT_BYTES.fetch_add(saturating_u64(input_bytes), Ordering::Relaxed);
    LAYOUT_TIME_NS.fetch_add(saturating_u64(elapsed.as_nanos()), Ordering::Relaxed);
}

pub(crate) fn record_search_request(target_count: usize, coalesced_queue_depth: usize) {
    SEARCH_REQUEST_COUNT.fetch_add(1, Ordering::Relaxed);
    SEARCH_TARGET_COUNT.fetch_add(saturating_u64(target_count), Ordering::Relaxed);
    update_max(
        &SEARCH_MAX_QUEUE_DEPTH,
        saturating_u64(coalesced_queue_depth),
    );
}

pub(crate) fn record_search_result_groups(rendered: usize, skipped: usize) {
    SEARCH_RESULT_GROUPS_RENDERED.fetch_add(saturating_u64(rendered), Ordering::Relaxed);
    SEARCH_RESULT_GROUPS_SKIPPED.fetch_add(saturating_u64(skipped), Ordering::Relaxed);
}

pub(crate) fn record_search_chunks(chunk_count: usize) {
    SEARCH_CHUNK_COUNT.fetch_add(saturating_u64(chunk_count), Ordering::Relaxed);
}

pub(crate) fn record_search_intra_buffer_workers(workers: usize) {
    update_max(&SEARCH_INTRA_BUFFER_MAX_WORKERS, saturating_u64(workers));
}

pub(crate) fn record_search_worker_active(elapsed: Duration) {
    SEARCH_WORKER_ACTIVE_NS.fetch_add(saturating_u64(elapsed.as_nanos()), Ordering::Relaxed);
}

pub(crate) fn record_layout_cache_hit() {
    LAYOUT_CACHE_HIT_COUNT.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn record_layout_cache_miss() {
    LAYOUT_CACHE_MISS_COUNT.fetch_add(1, Ordering::Relaxed);
    #[cfg(test)]
    test_support::count_layout_cache_miss();
}

fn reset_counter(counter: &AtomicU64) {
    counter.store(0, Ordering::Relaxed);
}

fn load_counter(counter: &AtomicU64) -> u64 {
    counter.load(Ordering::Relaxed)
}

pub(crate) fn update_max(counter: &AtomicU64, value: u64) {
    let mut current = counter.load(Ordering::Relaxed);
    while value > current {
        match counter.compare_exchange_weak(current, value, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => break,
            Err(next) => current = next,
        }
    }
}

fn divide_u64(total: u64, count: u64) -> f64 {
    if count == 0 {
        0.0
    } else {
        (total as f64) / (count as f64)
    }
}

fn saturating_u64(value: impl TryInto<u64>) -> u64 {
    value.try_into().unwrap_or(u64::MAX)
}
