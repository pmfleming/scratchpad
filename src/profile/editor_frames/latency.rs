//! Frame latency percentiles and the Markdown zero-work assertion the frame
//! benches and tests apply.
use super::{EDITOR_FRAME_BUDGET_MS, EDITOR_FRAME_P99_BUDGET_MS};
use crate::app::capacity_metrics::CapacityMetricsSnapshot;
use serde::Serialize;

/// Per-frame latency percentiles, by the empirical nearest-rank method the
/// realistic frame probe uses.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct FrameLatencySummary {
    pub frame_count: usize,
    pub(crate) mean_ms: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub max_ms: f64,
}

impl FrameLatencySummary {
    #[must_use]
    pub fn from_samples(elapsed_ns: &[u128]) -> Self {
        let mut sorted = elapsed_ns.to_vec();
        sorted.sort_unstable();
        let total: u128 = sorted.iter().sum();
        let mean_ns = if sorted.is_empty() {
            0.0
        } else {
            total as f64 / sorted.len() as f64
        };
        Self {
            frame_count: sorted.len(),
            mean_ms: mean_ns / 1e6,
            p50_ms: nearest_rank_ms(&sorted, 0.50),
            p95_ms: nearest_rank_ms(&sorted, 0.95),
            p99_ms: nearest_rank_ms(&sorted, 0.99),
            max_ms: sorted.last().map_or(0.0, |ns| *ns as f64 / 1e6),
        }
    }

    /// The realistic frame probe's rule: p95 over the frame budget or p99
    /// over the tail budget.
    #[must_use]
    pub fn over_budget(&self) -> bool {
        self.p95_ms > EDITOR_FRAME_BUDGET_MS || self.p99_ms > EDITOR_FRAME_P99_BUDGET_MS
    }
}

fn nearest_rank_ms(sorted: &[u128], percentile: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let rank = (percentile * sorted.len() as f64).ceil() as usize;
    sorted[rank.saturating_sub(1).min(sorted.len() - 1)] as f64 / 1e6
}

/// Panic unless no Markdown work was recorded between the two snapshots.
/// Benches and tests call this across runs with Markdown off.
pub fn assert_no_markdown_work(
    before: &CapacityMetricsSnapshot,
    after: &CapacityMetricsSnapshot,
    context: &str,
) {
    let work = after.markdown_work_since(before);
    assert!(
        work.is_empty(),
        "{context}: Markdown work was recorded with Markdown off: {work:?}"
    );
}
