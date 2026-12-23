//! Each workload at its smallest useful size, checking the totals it
//! reports against counts derived from the workload's own definition.
use super::support::plain_text_of_size;
use super::*;

/// The plain profile line is 56 bytes; the search corpus line is 80 bytes
/// and holds one `needle`.
const PLAIN_LINE: usize = 56;
const CORPUS_LINE: usize = 80;

#[test]
fn workspace_workloads_count_their_operations() {
    for (label, total, expected) in [
        // Three tabs: activations 1,2,1,0 and two reorders, twice.
        ("tab operations", run_tab_operations_profile(3, 2), 12),
        // Four tiles: three split resizes plus four rebalanced views, twice.
        ("tile layout", run_tab_tile_layout_profile(4, 512, 2), 14),
        // Four views: three forward and three back, twice.
        (
            "view navigation",
            run_view_navigation_profile(4, 512, 2),
            12,
        ),
        // Split, close the extra view, rebalance three views: 5, twice.
        ("split stress", run_split_stress_profile(3, 512, 2), 10),
    ] {
        assert_eq!(total, expected, "{label}");
    }
}

#[test]
fn search_workloads_find_every_needle() {
    // Two tabs of twelve corpus lines, one needle each, searched once.
    assert_eq!(run_search_all_tabs_profile(2, 1024, 1), 24);
    // Plain text holds no needle.
    assert_eq!(run_search_current_app_state_profile(2, 1024, 1), 0);
    let plain_bytes = 1024 / PLAIN_LINE * PLAIN_LINE;
    let corpus_bytes = 1024 / CORPUS_LINE * CORPUS_LINE;
    let query = PROFILE_QUERY.len();
    // Requests carry each file once, however many views show it.
    assert_eq!(
        run_search_dispatch_current_profile(2, 1024, 3),
        3 * (2 * plain_bytes + query)
    );
    assert_eq!(
        run_search_dispatch_all_tabs_profile(2, 1024, 3),
        3 * (2 * corpus_bytes + query)
    );
}

#[test]
fn many_file_lazy_open_installs_every_file() {
    let root = tempfile::tempdir().unwrap();
    let paths: Vec<_> = (0..3)
        .map(|i| {
            crate::app::app_state::test_support::write_file(root.path(), &format!("{i}.txt"), "x")
        })
        .collect();
    assert_eq!(run_many_file_lazy_open_profile(&paths), 3);
}

#[test]
fn text_workloads_report_the_sizes_they_touch() {
    let text = plain_text_of_size(1024);
    assert_eq!(text.len(), 1024 / PLAIN_LINE * PLAIN_LINE);
    assert!(text.lines().all(|line| line.len() == PLAIN_LINE - 1));

    // A fresh buffer's snapshot: its characters at revision 0, twice.
    assert_eq!(run_document_snapshot_profile(1024, 2), 2 * text.len());
    // The whole small file fits one viewport: its text and its char span.
    assert_eq!(run_viewport_extraction_profile(1024, 3), 3 * 2 * text.len());
    // Every viewport lays out at least one row per visible line.
    assert!(run_scroll_stress_profile(1024, 2) >= 2 * text.lines().count());
    // Each paste grows the file by the inserted text; the total adds lines.
    let insert = plain_text_of_size(PLAIN_LINE).len();
    let bytes_after = |k: usize| text.len() + k * insert;
    let lines_after = |k: usize| text.lines().count() + k;
    assert_eq!(
        run_paste_stress_profile(1024, PLAIN_LINE, 2),
        (1..=2)
            .map(|k| bytes_after(k) + lines_after(k) + 1)
            .sum::<usize>()
    );
    let _metrics = crate::app::capacity_metrics::metrics_test_guard();
    assert!(run_ui_render_frame_profile(1024, 2) > 0);
}

#[test]
fn byte_sizes_and_panic_messages_read_naturally() {
    for (value, text) in [
        (512, "512 B"),
        (2 * KB, "2 KB"),
        (3 * MB / 2, "1.5 MB"),
        (2 * GB, "2.0 GB"),
    ] {
        assert_eq!(human_bytes(value), text);
    }
    let message = |payload: Box<dyn std::any::Any + Send>| panic_payload_message(payload);
    assert_eq!(message(Box::new("static")), "static");
    assert_eq!(message(Box::new(String::from("owned"))), "owned");
    assert_eq!(message(Box::new(7_u8)), "unknown panic");
}
