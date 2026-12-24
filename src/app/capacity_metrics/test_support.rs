//! The lock that keeps tests recording Markdown work apart from tests that
//! read or reset the global counters.

/// Keeps tests that record Markdown work out of the measured interval of a
/// test that reads or resets the global counters. A reading test takes it
/// exclusively with [`metrics_test_guard`]; a test that only records takes
/// it shared with [`markdown_work_guard`], so recording tests run together.
/// Either lets the Markdown recorders check that a recording test holds it.
pub(crate) static CAPACITY_METRICS_TEST_LOCK: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// [`CAPACITY_METRICS_TEST_LOCK`], held by the test thread that took
/// it: exclusively by a test that reads or resets the counters, shared by a
/// test that only records Markdown work.
pub(crate) struct MetricsTestGuard {
    _exclusive: Option<std::sync::RwLockWriteGuard<'static, ()>>,
    _shared: Option<std::sync::RwLockReadGuard<'static, ()>>,
}

thread_local! {
    static HOLDS_METRICS_LOCK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static SHARES_METRICS_LOCK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Serialises a test that reads or resets the global counters with every
/// other test that takes the lock, exclusively or shared.
pub(crate) fn metrics_test_guard() -> MetricsTestGuard {
    let lock = CAPACITY_METRICS_TEST_LOCK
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
pub(crate) fn markdown_work_guard() -> MetricsTestGuard {
    let lock = CAPACITY_METRICS_TEST_LOCK
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    HOLDS_METRICS_LOCK.set(true);
    SHARES_METRICS_LOCK.set(true);
    MetricsTestGuard {
        _exclusive: None,
        _shared: Some(lock),
    }
}

impl Drop for MetricsTestGuard {
    fn drop(&mut self) {
        HOLDS_METRICS_LOCK.set(false);
        SHARES_METRICS_LOCK.set(false);
    }
}

/// A test that shares the lock runs alongside other recording tests, so the
/// counters it would read or reset are not its own.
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
/// Markdown-off zero-work assertion running in parallel could see it. So must
/// a reset, which would take a reading test's counts away.
/// Threads a test or the app spawns are not named so and are not checked.
pub(super) fn check_test_holds_lock() {
    let thread = std::thread::current();
    let test_thread = thread.name().is_some_and(|name| name.contains("::"));
    assert!(
        !test_thread || HOLDS_METRICS_LOCK.get(),
        "{:?} records Markdown work, or resets the counters, without holding \
         CAPACITY_METRICS_TEST_LOCK (take capacity_metrics::markdown_work_guard() \
         or metrics_test_guard())",
        thread.name()
    );
}

thread_local! {
    static LAYOUT_CACHE_MISSES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

pub(super) fn count_layout_cache_miss() {
    LAYOUT_CACHE_MISSES.set(LAYOUT_CACHE_MISSES.get() + 1);
}

/// Editor layouts made on this thread so far. The global counter has those of
/// every test that draws an editor at the same time: plain text is drawn
/// without a guard.
pub(crate) fn layout_cache_misses_here() -> u64 {
    LAYOUT_CACHE_MISSES.get()
}
