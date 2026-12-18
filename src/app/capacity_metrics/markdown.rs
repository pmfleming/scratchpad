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
pub fn record_markdown_parse() {
    #[cfg(test)]
    check_test_holds_lock();
    PARSE_COUNT.fetch_add(1, Ordering::Relaxed);
}

/// `lines` classifier calls made in one batch, as the background fence scan
/// does per step instead of one atomic increment per line.
pub fn record_markdown_parse_lines(lines: usize) {
    #[cfg(test)]
    check_test_holds_lock();
    PARSE_COUNT.fetch_add(saturating_u64(lines), Ordering::Relaxed);
}

/// One table cell measured for column alignment (a width-cache miss).
pub fn record_markdown_cell_width_measurement() {
    #[cfg(test)]
    check_test_holds_lock();
    CELL_WIDTH_MEASUREMENT_COUNT.fetch_add(1, Ordering::Relaxed);
}

/// One fence-index build or resumed scan step.
pub fn record_markdown_fence_index_build() {
    #[cfg(test)]
    check_test_holds_lock();
    FENCE_INDEX_BUILD_COUNT.fetch_add(1, Ordering::Relaxed);
}

/// One call of the table locator, cached or not.
pub fn record_markdown_table_locator_call() {
    #[cfg(test)]
    check_test_holds_lock();
    TABLE_LOCATOR_CALL_COUNT.fetch_add(1, Ordering::Relaxed);
}

/// One read of document text outside the pinned visible slice, made on behalf
/// of Markdown.
pub fn record_markdown_read_beyond_slice(bytes: usize) {
    #[cfg(test)]
    check_test_holds_lock();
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
    pub fn markdown_work(&self) -> [(&'static str, u64); 6] {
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

/// [`super::CAPACITY_METRICS_TEST_LOCK`], held by the test thread that took
/// it: exclusively by a test that reads or resets the counters, shared by a
/// test that only records Markdown work.
#[cfg(test)]
pub(crate) struct MetricsTestGuard {
    _exclusive: Option<std::sync::RwLockWriteGuard<'static, ()>>,
    _shared: Option<std::sync::RwLockReadGuard<'static, ()>>,
}

#[cfg(test)]
thread_local! {
    static HOLDS_METRICS_LOCK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static SHARES_METRICS_LOCK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Serialises a test that reads or resets the global counters with every
/// other test that takes the lock, exclusively or shared.
#[cfg(test)]
pub(crate) fn metrics_test_guard() -> MetricsTestGuard {
    let lock = super::CAPACITY_METRICS_TEST_LOCK
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    HOLDS_METRICS_LOCK.set(true);
    MetricsTestGuard {
        _exclusive: Some(lock),
        _shared: None,
    }
}

/// Lets a test record Markdown work alongside other tests that only record
/// it, but never while a test that reads or resets the counters runs. A test
/// holding this must not read or reset the counters itself.
#[cfg(test)]
pub(crate) fn markdown_work_guard() -> MetricsTestGuard {
    let lock = super::CAPACITY_METRICS_TEST_LOCK
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    HOLDS_METRICS_LOCK.set(true);
    SHARES_METRICS_LOCK.set(true);
    MetricsTestGuard {
        _exclusive: None,
        _shared: Some(lock),
    }
}

#[cfg(test)]
impl Drop for MetricsTestGuard {
    fn drop(&mut self) {
        HOLDS_METRICS_LOCK.set(false);
        SHARES_METRICS_LOCK.set(false);
    }
}

/// A test that shares the lock runs alongside other recording tests, so the
/// counters it would read or reset are not its own.
#[cfg(test)]
pub(super) fn check_test_may_read_counters() {
    assert!(
        !SHARES_METRICS_LOCK.get(),
        "{:?} reads or resets the capacity counters under markdown_work_guard; \
         take metrics_test_guard instead",
        std::thread::current().name()
    );
}

/// Markdown work recorded on a test's own thread (libtest names it after
/// the test's path) must come from a test that holds the lock, or a
/// Markdown-off zero-work assertion running in parallel could see it.
/// Threads a test or the app spawns are not named so and are not checked.
#[cfg(test)]
fn check_test_holds_lock() {
    let thread = std::thread::current();
    let test_thread = thread.name().is_some_and(|name| name.contains("::"));
    assert!(
        !test_thread || HOLDS_METRICS_LOCK.get(),
        "{:?} records Markdown work without holding CAPACITY_METRICS_TEST_LOCK \
         (take capacity_metrics::markdown_work_guard())",
        thread.name()
    );
}
