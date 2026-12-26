//! Phase 8: central memory budget accountant.
//!
//! Caches that hold revision-scoped or viewport-adjacent reusable state report
//! their byte usage by category here. The values are global counters surfaced
//! through capacity reports and consulted by the cache eviction policies as a
//! soft pressure signal.
//!
//! The budget is intentionally a lightweight, contention-free accountant: no
//! locks, no scheduling. Caches stay responsible for their own LRU eviction.
//! When a reading at a given category exceeds its soft cap, callers should
//! evict more aggressively at the next safe point (e.g. between frames).

use std::sync::atomic::{AtomicU64, Ordering};

use super::capacity_metrics::update_max;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum BudgetCategory {
    /// Cached `egui::Galley`s and bounded viewport layout records.
    Layout,
    /// Markdown fence indexes (the fence lines of documents with Markdown on).
    /// An index that would exceed the cap stops growing; lines past that
    /// point stay unknown, so Markdown shows them as plain text.
    MarkdownFenceIndex,
    /// Markdown table locators (the grid tables found in documents with
    /// Markdown on). Under pressure a locator keeps only the tables in view.
    MarkdownTables,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct MemoryBudgetSnapshot {
    pub(crate) layout_bytes: u64,
    pub(crate) layout_peak_bytes: u64,
    pub(crate) markdown_fence_index_bytes: u64,
    pub(crate) markdown_fence_index_peak_bytes: u64,
    pub(crate) markdown_tables_bytes: u64,
    pub(crate) markdown_tables_peak_bytes: u64,
}

/// Soft cap per category; readings above the cap should trigger eviction at
/// the next safe boundary. Layout caches are bounded to a few megabytes per
/// view because layouts rebuild quickly.
pub(crate) const LAYOUT_BUDGET_BYTES: u64 = 32 * 1024 * 1024;

/// Hard cap for all Markdown fence indexes together. Real documents have a
/// few hundred fence lines; 16 MiB holds about 700,000.
pub(crate) const MARKDOWN_FENCE_INDEX_BUDGET_BYTES: u64 = 16 * 1024 * 1024;

/// Cap for all Markdown table locators together: a table takes about three
/// times its text, so this holds thousands of everyday tables, or two of the
/// largest a grid may be.
pub(crate) const MARKDOWN_TABLES_BUDGET_BYTES: u64 = 64 * 1024 * 1024;

static LAYOUT_BYTES: AtomicU64 = AtomicU64::new(0);
static LAYOUT_PEAK: AtomicU64 = AtomicU64::new(0);
static MARKDOWN_FENCE_INDEX_BYTES: AtomicU64 = AtomicU64::new(0);
static MARKDOWN_FENCE_INDEX_PEAK: AtomicU64 = AtomicU64::new(0);
static MARKDOWN_TABLES_BYTES: AtomicU64 = AtomicU64::new(0);
static MARKDOWN_TABLES_PEAK: AtomicU64 = AtomicU64::new(0);
static LAYOUT_RELIEF: AtomicU64 = AtomicU64::new(0);
static MARKDOWN_FENCE_INDEX_RELIEF: AtomicU64 = AtomicU64::new(0);
static MARKDOWN_TABLES_RELIEF: AtomicU64 = AtomicU64::new(0);

fn counters(category: BudgetCategory) -> (&'static AtomicU64, &'static AtomicU64, u64) {
    match category {
        BudgetCategory::Layout => (&LAYOUT_BYTES, &LAYOUT_PEAK, LAYOUT_BUDGET_BYTES),
        BudgetCategory::MarkdownFenceIndex => (
            &MARKDOWN_FENCE_INDEX_BYTES,
            &MARKDOWN_FENCE_INDEX_PEAK,
            MARKDOWN_FENCE_INDEX_BUDGET_BYTES,
        ),
        BudgetCategory::MarkdownTables => (
            &MARKDOWN_TABLES_BYTES,
            &MARKDOWN_TABLES_PEAK,
            MARKDOWN_TABLES_BUDGET_BYTES,
        ),
    }
}

pub(crate) fn record_alloc(category: BudgetCategory, bytes: usize) {
    let bytes = bytes as u64;
    let (current, peak, _cap) = counters(category);
    let new = current.fetch_add(bytes, Ordering::Relaxed) + bytes;
    update_max(peak, new);
}

pub(crate) fn record_free(category: BudgetCategory, bytes: usize) {
    let (current, _peak, cap) = counters(category);
    let bytes = bytes as u64;
    // `fetch_update` only fails when the closure returns `None`, which it never does.
    let before = current
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |existing| {
            Some(existing.saturating_sub(bytes))
        })
        .unwrap_or_else(|existing| existing);
    if before > cap && before.saturating_sub(bytes) <= cap {
        relief(category).fetch_add(1, Ordering::Relaxed);
    }
}

/// Changes each time a free brings the category from over its cap to within
/// it: what was refused for lack of room may now fit. A cache that kept a
/// result degraded by the budget can key on it to be rebuilt once, when room
/// is freed, and not on every use while the pressure lasts.
#[must_use]
pub(crate) fn relief_generation(category: BudgetCategory) -> u64 {
    relief(category).load(Ordering::Relaxed)
}

fn relief(category: BudgetCategory) -> &'static AtomicU64 {
    match category {
        BudgetCategory::Layout => &LAYOUT_RELIEF,
        BudgetCategory::MarkdownFenceIndex => &MARKDOWN_FENCE_INDEX_RELIEF,
        BudgetCategory::MarkdownTables => &MARKDOWN_TABLES_RELIEF,
    }
}

#[must_use]
pub(crate) fn over_budget(category: BudgetCategory) -> bool {
    let (current, _peak, cap) = counters(category);
    current.load(Ordering::Relaxed) > cap
}

/// Bytes still available under the category's cap.
#[must_use]
pub(crate) fn remaining(category: BudgetCategory) -> u64 {
    let (current, _peak, cap) = counters(category);
    cap.saturating_sub(current.load(Ordering::Relaxed))
}

pub fn snapshot() -> MemoryBudgetSnapshot {
    MemoryBudgetSnapshot {
        layout_bytes: LAYOUT_BYTES.load(Ordering::Relaxed),
        layout_peak_bytes: LAYOUT_PEAK.load(Ordering::Relaxed),
        markdown_fence_index_bytes: MARKDOWN_FENCE_INDEX_BYTES.load(Ordering::Relaxed),
        markdown_fence_index_peak_bytes: MARKDOWN_FENCE_INDEX_PEAK.load(Ordering::Relaxed),
        markdown_tables_bytes: MARKDOWN_TABLES_BYTES.load(Ordering::Relaxed),
        markdown_tables_peak_bytes: MARKDOWN_TABLES_PEAK.load(Ordering::Relaxed),
    }
}

/// Resets the layout counters. The Markdown counters track live indexes and
/// locators, which a reset would make negative when they are dropped, so
/// only their peaks restart from the current reading.
pub fn reset() {
    LAYOUT_BYTES.store(0, Ordering::Relaxed);
    LAYOUT_PEAK.store(0, Ordering::Relaxed);
    MARKDOWN_FENCE_INDEX_PEAK.store(
        MARKDOWN_FENCE_INDEX_BYTES.load(Ordering::Relaxed),
        Ordering::Relaxed,
    );
    MARKDOWN_TABLES_PEAK.store(
        MARKDOWN_TABLES_BYTES.load(Ordering::Relaxed),
        Ordering::Relaxed,
    );
}
