use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::Serialize;

use super::{load_counter, reset_counter, saturating_u64, update_max};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct BackgroundIoLaneMetricsSnapshot {
    pub(crate) requests: u64,
    pub(crate) active_ns: u64,
    pub(crate) max_queue_depth: u64,
    pub(crate) saturation_count: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BackgroundIoLane {
    Path,
    Session,
    Analysis,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct MetricsSnapshot {
    pub(crate) path: BackgroundIoLaneMetricsSnapshot,
    pub(crate) session: BackgroundIoLaneMetricsSnapshot,
    pub(crate) analysis: BackgroundIoLaneMetricsSnapshot,
}

/// Lane counters are indexed by `BackgroundIoLane as usize`.
const LANE_COUNT: usize = BackgroundIoLane::Analysis as usize + 1;
static REQUESTS: [AtomicU64; LANE_COUNT] = [const { AtomicU64::new(0) }; LANE_COUNT];
static ACTIVE_NS: [AtomicU64; LANE_COUNT] = [const { AtomicU64::new(0) }; LANE_COUNT];
static MAX_QUEUE_DEPTH: [AtomicU64; LANE_COUNT] = [const { AtomicU64::new(0) }; LANE_COUNT];
static SATURATION_COUNT: [AtomicU64; LANE_COUNT] = [const { AtomicU64::new(0) }; LANE_COUNT];

pub(super) fn reset() {
    REQUESTS
        .iter()
        .chain(&ACTIVE_NS)
        .chain(&MAX_QUEUE_DEPTH)
        .chain(&SATURATION_COUNT)
        .for_each(reset_counter);
}

pub(super) fn snapshot() -> MetricsSnapshot {
    MetricsSnapshot {
        path: lane_snapshot(BackgroundIoLane::Path),
        session: lane_snapshot(BackgroundIoLane::Session),
        analysis: lane_snapshot(BackgroundIoLane::Analysis),
    }
}

pub(crate) fn record_background_io_lane(lane: BackgroundIoLane, elapsed: Duration) {
    REQUESTS[lane as usize].fetch_add(1, Ordering::Relaxed);
    ACTIVE_NS[lane as usize].fetch_add(saturating_u64(elapsed.as_nanos()), Ordering::Relaxed);
}

pub(crate) fn record_background_io_queue_depth(lane: BackgroundIoLane, depth: usize) {
    update_max(&MAX_QUEUE_DEPTH[lane as usize], saturating_u64(depth));
}

pub(crate) fn record_background_io_saturation(lane: BackgroundIoLane) {
    SATURATION_COUNT[lane as usize].fetch_add(1, Ordering::Relaxed);
}

fn lane_snapshot(lane: BackgroundIoLane) -> BackgroundIoLaneMetricsSnapshot {
    let lane = lane as usize;
    BackgroundIoLaneMetricsSnapshot {
        requests: load_counter(&REQUESTS[lane]),
        active_ns: load_counter(&ACTIVE_NS[lane]),
        max_queue_depth: load_counter(&MAX_QUEUE_DEPTH[lane]),
        saturation_count: load_counter(&SATURATION_COUNT[lane]),
    }
}
