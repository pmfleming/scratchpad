use super::background_io::BackgroundIoLaneMetricsSnapshot;
use super::metrics_test_guard;
use super::{
    BackgroundIoLane, CapacityMetricsSnapshot, FramePhase, capacity_metrics_snapshot,
    record_background_io_lane, record_background_io_queue_depth, record_background_io_saturation,
    record_frame, record_frame_phase, reset_capacity_metrics,
};
use std::time::Duration;

#[test]
fn snapshot_groups_background_io_lane_metrics() {
    let _guard = metrics_test_guard();
    reset_capacity_metrics();
    record_background_io_lane(BackgroundIoLane::Path, Duration::from_millis(2));
    record_background_io_queue_depth(BackgroundIoLane::Path, 7);
    record_background_io_saturation(BackgroundIoLane::Path);

    let lane = capacity_metrics_snapshot().background_io_lane(BackgroundIoLane::Path);
    assert_eq!(lane.requests, 1);
    assert_eq!(lane.active_ns, 2_000_000);
    assert_eq!(lane.max_queue_depth, 7);
    assert_eq!(lane.saturation_count, 1);
}

#[test]
fn snapshot_groups_frame_phase_metrics() {
    let _guard = metrics_test_guard();
    reset_capacity_metrics();
    record_frame_phase(FramePhase::Prepare, Duration::from_millis(10));
    record_frame_phase(FramePhase::Prepare, Duration::from_millis(3));

    let phase = capacity_metrics_snapshot().frame_phase(FramePhase::Prepare);
    assert_eq!(phase.total_ns, 13_000_000);
    assert_eq!(phase.max_ns, 10_000_000);
}

#[test]
fn histogram_overflow_does_not_clip_long_stalls() {
    let mut snapshot = CapacityMetricsSnapshot {
        frame_count: 100,
        frame_time_bucket_width_ns: 500_000,
        frame_time_max_ns: 250_000_000,
        ..Default::default()
    };
    snapshot.frame_time_bucket_counts[0] = 95;
    snapshot.frame_time_bucket_counts[31] = 5;
    assert_eq!(snapshot.frame_time_percentile_ns(0.50), 500_000.0);
    assert_eq!(snapshot.frame_time_percentile_ns(0.99), 250_000_000.0);
}

#[test]
fn snapshot_reports_frame_time_summary_metrics() {
    let _guard = metrics_test_guard();
    reset_capacity_metrics();
    record_frame(Duration::from_millis(1));
    record_frame(Duration::from_millis(3));

    let snapshot = capacity_metrics_snapshot();
    assert_eq!(snapshot.frame_time_mean_ns(), 2_000_000.0);
    assert_eq!(snapshot.frame_time_percentile_ns(0.50), 1_000_000.0);
    assert_eq!(snapshot.frame_time_percentile_ns(0.95), 3_000_000.0);
    assert_eq!(
        CapacityMetricsSnapshot::default().frame_time_percentile_ns(0.95),
        0.0
    );
}

#[test]
fn markdown_work_counters_report_only_work_done_since_a_snapshot() {
    let _guard = metrics_test_guard();
    let before = capacity_metrics_snapshot();
    assert_eq!(capacity_metrics_snapshot().markdown_work_since(&before), []);

    super::record_markdown_parse();
    super::record_markdown_cell_width_measurement();
    super::record_markdown_fence_index_build();
    super::record_markdown_table_locator_call();
    super::record_markdown_read_beyond_slice(4096);
    let after = capacity_metrics_snapshot();

    assert_eq!(
        after.markdown_work_since(&before),
        [
            ("markdown_parse_count", 1),
            ("markdown_cell_width_measurement_count", 1),
            ("markdown_fence_index_build_count", 1),
            ("markdown_table_locator_call_count", 1),
            ("markdown_read_beyond_slice_count", 1),
            ("markdown_read_beyond_slice_bytes", 4096),
        ]
    );
    reset_capacity_metrics();
    assert!(
        capacity_metrics_snapshot()
            .markdown_work()
            .iter()
            .all(|(_, count)| *count == 0)
    );
}

impl CapacityMetricsSnapshot {
    #[must_use]
    fn background_io_lane(&self, lane: BackgroundIoLane) -> BackgroundIoLaneMetricsSnapshot {
        match lane {
            BackgroundIoLane::Path => BackgroundIoLaneMetricsSnapshot {
                requests: self.background_io_path_requests,
                active_ns: self.background_io_path_active_ns,
                max_queue_depth: self.background_io_path_max_queue_depth,
                saturation_count: self.background_io_path_saturation_count,
            },
            BackgroundIoLane::Session => BackgroundIoLaneMetricsSnapshot {
                requests: self.background_io_session_requests,
                active_ns: self.background_io_session_active_ns,
                max_queue_depth: self.background_io_session_max_queue_depth,
                saturation_count: self.background_io_session_saturation_count,
            },
            BackgroundIoLane::Analysis => BackgroundIoLaneMetricsSnapshot {
                requests: self.background_io_analysis_requests,
                active_ns: self.background_io_analysis_active_ns,
                max_queue_depth: self.background_io_analysis_max_queue_depth,
                saturation_count: self.background_io_analysis_saturation_count,
            },
        }
    }
}
