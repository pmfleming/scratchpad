//! Work that only Markdown may do. With Markdown off, which is the default for
//! every file, each of these counters must stay zero for a whole benchmark or
//! test run. The Markdown code paths call the recorders; nothing else does.
use super::{CapacityMetricsSnapshot, load_counter, reset_counter, saturating_u64};
use std::sync::atomic::{AtomicU64, Ordering};

static PARSE_COUNT: AtomicU64 = AtomicU64::new(0);
static CELL_WIDTH_MEASUREMENT_COUNT: AtomicU64 = AtomicU64::new(0);
static FENCE_INDEX_BUILD_COUNT: AtomicU64 = AtomicU64::new(0);
static TABLE_LOCATOR_CALL_COUNT: AtomicU64 = AtomicU64::new(0);
static READ_BEYOND_SLICE_COUNT: AtomicU64 = AtomicU64::new(0);
static READ_BEYOND_SLICE_BYTES: AtomicU64 = AtomicU64::new(0);

/// One call of the Markdown line classifier (headings, fences, table rows).
#[cfg(test)]
pub(crate) fn record_markdown_parse() {
    super::test_support::check_test_holds_lock();
    PARSE_COUNT.fetch_add(1, Ordering::Relaxed);
}

/// `lines` classifier calls made in one batch, as the background fence scan
/// does per step instead of one atomic increment per line.
pub(crate) fn record_markdown_parse_lines(lines: usize) {
    #[cfg(test)]
    super::test_support::check_test_holds_lock();
    PARSE_COUNT.fetch_add(saturating_u64(lines), Ordering::Relaxed);
}

/// One table cell measured for column alignment (a width-cache miss).
pub(crate) fn record_markdown_cell_width_measurement() {
    #[cfg(test)]
    super::test_support::check_test_holds_lock();
    CELL_WIDTH_MEASUREMENT_COUNT.fetch_add(1, Ordering::Relaxed);
}

/// One fence-index build or resumed scan step.
pub(crate) fn record_markdown_fence_index_build() {
    #[cfg(test)]
    super::test_support::check_test_holds_lock();
    FENCE_INDEX_BUILD_COUNT.fetch_add(1, Ordering::Relaxed);
}

/// One call of the table locator, cached or not.
pub(crate) fn record_markdown_table_locator_call() {
    #[cfg(test)]
    super::test_support::check_test_holds_lock();
    TABLE_LOCATOR_CALL_COUNT.fetch_add(1, Ordering::Relaxed);
}

/// One read of document text outside the pinned visible slice, made on behalf
/// of Markdown.
pub(crate) fn record_markdown_read_beyond_slice(bytes: usize) {
    #[cfg(test)]
    super::test_support::check_test_holds_lock();
    READ_BEYOND_SLICE_COUNT.fetch_add(1, Ordering::Relaxed);
    READ_BEYOND_SLICE_BYTES.fetch_add(saturating_u64(bytes), Ordering::Relaxed);
}

pub(super) struct MarkdownWorkCounts {
    pub(super) parse_count: u64,
    pub(super) cell_width_measurement_count: u64,
    pub(super) fence_index_build_count: u64,
    pub(super) table_locator_call_count: u64,
    pub(super) read_beyond_slice_count: u64,
    pub(super) read_beyond_slice_bytes: u64,
}

pub(super) fn snapshot() -> MarkdownWorkCounts {
    MarkdownWorkCounts {
        parse_count: load_counter(&PARSE_COUNT),
        cell_width_measurement_count: load_counter(&CELL_WIDTH_MEASUREMENT_COUNT),
        fence_index_build_count: load_counter(&FENCE_INDEX_BUILD_COUNT),
        table_locator_call_count: load_counter(&TABLE_LOCATOR_CALL_COUNT),
        read_beyond_slice_count: load_counter(&READ_BEYOND_SLICE_COUNT),
        read_beyond_slice_bytes: load_counter(&READ_BEYOND_SLICE_BYTES),
    }
}

pub(super) fn reset() {
    [
        &PARSE_COUNT,
        &CELL_WIDTH_MEASUREMENT_COUNT,
        &FENCE_INDEX_BUILD_COUNT,
        &TABLE_LOCATOR_CALL_COUNT,
        &READ_BEYOND_SLICE_COUNT,
        &READ_BEYOND_SLICE_BYTES,
    ]
    .into_iter()
    .for_each(reset_counter);
}

impl CapacityMetricsSnapshot {
    /// Every Markdown work counter by name, in a fixed order.
    #[must_use]
    pub(crate) fn markdown_work(&self) -> [(&'static str, u64); 6] {
        [
            ("markdown_parse_count", self.markdown_parse_count),
            (
                "markdown_cell_width_measurement_count",
                self.markdown_cell_width_measurement_count,
            ),
            (
                "markdown_fence_index_build_count",
                self.markdown_fence_index_build_count,
            ),
            (
                "markdown_table_locator_call_count",
                self.markdown_table_locator_call_count,
            ),
            (
                "markdown_read_beyond_slice_count",
                self.markdown_read_beyond_slice_count,
            ),
            (
                "markdown_read_beyond_slice_bytes",
                self.markdown_read_beyond_slice_bytes,
            ),
        ]
    }

    /// The Markdown counters that recorded work since `before`. Empty means
    /// no Markdown work happened in between.
    #[must_use]
    pub fn markdown_work_since(&self, before: &Self) -> Vec<(&'static str, u64)> {
        self.markdown_work()
            .into_iter()
            .zip(before.markdown_work())
            .map(|((name, after), (_, before))| (name, after.saturating_sub(before)))
            .filter(|(_, delta)| *delta > 0)
            .collect()
    }
}
