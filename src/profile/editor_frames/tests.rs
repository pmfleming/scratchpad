//! Each interaction must reach the real editor and do the work its bench
//! claims to measure. Sizes are scaled down; the code paths are the same.
use super::{
    EditorFrameFixture, EditorFrameHarness, EditorFrameInteraction, EditorFrameWorkload,
    FrameLatencySummary, TYPING_SCRIPT,
};
use crate::ScratchpadApp;
use crate::app::domain::EditorViewState;
use crate::app::ui::scrolling::DisplayRow;

fn small(fixture: EditorFrameFixture, interaction: EditorFrameInteraction) -> EditorFrameHarness {
    let mut workload = EditorFrameWorkload::standard(fixture, interaction);
    workload.document_bytes = workload.document_bytes.min(1024 * 1024);
    workload.tab_count = workload.tab_count.min(40);
    EditorFrameHarness::new(workload)
}

fn active_view(app: &ScratchpadApp) -> &EditorViewState {
    app.tab_manager
        .active_tab()
        .and_then(|tab| tab.layout.active_view())
        .expect("active view")
}

/// The first visible character of every view in the active tab. The wheel
/// scrolls whichever view is under the pointer, not necessarily the focused one.
fn first_row_starts(app: &ScratchpadApp) -> Vec<Option<u32>> {
    let tab = app.tab_manager.active_tab().expect("tab");
    tab.layout
        .views
        .iter()
        .map(|view| {
            view.latest_display_snapshot
                .as_ref()
                .and_then(|snapshot| snapshot.row_char_range(DisplayRow(0)))
                .map(|range| range.start)
        })
        .collect()
}

#[test]
fn typing_edits_the_focused_buffer_every_frame_and_the_script_is_net_zero() {
    for fixture in EditorFrameFixture::ALL {
        let mut harness = small(fixture, EditorFrameInteraction::Typing);
        let buffer = |harness: &EditorFrameHarness| {
            let tab = harness.app().tab_manager.active_tab().expect("tab");
            let view = tab.layout.active_view().expect("view");
            let buffer = tab.buffer_for_view(view.id).expect("buffer");
            (buffer.document_revision(), buffer.text())
        };
        let (mut revision, original) = buffer(&harness);
        for _ in 0..TYPING_SCRIPT.len() {
            let _ = harness.run_frame();
            let (next, _) = buffer(&harness);
            assert_ne!(next, revision, "{fixture:?}: every typing frame edits");
            revision = next;
        }
        assert_eq!(buffer(&harness).1, original, "{fixture:?}");
    }
}

#[test]
fn selection_drag_extends_a_selection_inside_the_editor() {
    for fixture in EditorFrameFixture::ALL {
        let mut harness = small(fixture, EditorFrameInteraction::SelectionDrag);
        let mut selections = Vec::new();
        for _ in 0..super::DRAG_FRAMES - 1 {
            let _ = harness.run_frame();
            let cursor = active_view(harness.app()).cursor_range.expect("cursor");
            selections.push(cursor.as_sorted_char_range());
        }
        let last = selections.last().cloned().expect("selection");
        assert!(!last.is_empty(), "{fixture:?}: drag selects text");
        selections.dedup();
        assert!(
            selections.len() > super::DRAG_FRAMES / 2,
            "{fixture:?}: the selection changes on most frames: {selections:?}"
        );
    }
}

#[test]
fn resize_rewraps_and_scroll_moves_the_visible_slice() {
    let mut harness = small(EditorFrameFixture::Prose, EditorFrameInteraction::Resize);
    let rows = |harness: &EditorFrameHarness| {
        active_view(harness.app())
            .latest_display_snapshot
            .as_ref()
            .map(|snapshot| snapshot.row_char_range(DisplayRow(1)))
    };
    let _ = harness.run_frame();
    let wide = rows(&harness);
    for _ in 1..super::RESIZE_STEPS {
        let _ = harness.run_frame();
    }
    assert_ne!(rows(&harness), wide, "narrowing changes where rows wrap");

    for fixture in EditorFrameFixture::ALL {
        let mut harness = small(fixture, EditorFrameInteraction::Scroll);
        let _ = harness.run_frame();
        let tops = first_row_starts(harness.app());
        for _ in 0..20 {
            let _ = harness.run_frame();
        }
        assert_ne!(first_row_starts(harness.app()), tops, "{fixture:?}");
    }
}

#[test]
fn latency_summary_uses_nearest_rank_percentiles() {
    let samples: Vec<u128> = (1..=100).map(|ms| ms * 1_000_000).collect();
    let summary = FrameLatencySummary::from_samples(&samples);
    assert_eq!(summary.frame_count, 100);
    assert_eq!(summary.p50_ms, 50.0);
    assert_eq!(summary.p95_ms, 95.0);
    assert_eq!(summary.p99_ms, 99.0);
    assert_eq!(summary.max_ms, 100.0);
    assert_eq!(summary.mean_ms, 50.5);
    assert!(summary.over_budget());
    assert_eq!(FrameLatencySummary::from_samples(&[]).frame_count, 0);
}

/// The Markdown fixtures measure what they claim: the index is built before
/// measurement, headings are drawn in the heading colour, and every
/// interaction keeps the index complete and in step with the text.
#[test]
fn markdown_fixtures_colour_headings_and_keep_the_index_current() {
    let _guard = crate::app::capacity_metrics::CAPACITY_METRICS_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let markdown_on = EditorFrameFixture::MARKDOWN
        .into_iter()
        .filter(|f| f.markdown());
    for fixture in markdown_on {
        for interaction in EditorFrameInteraction::ALL {
            let mut harness = small(fixture, interaction);
            harness.warm_up(TYPING_SCRIPT.len() * 2);
            let app = harness.app();
            let tab = app.tab_manager.active_tab().expect("tab");
            let buffer = tab.active_buffer();
            assert!(buffer.markdown);
            let index = app.markdown_fence_index(buffer.id).expect("index");
            assert_eq!(
                index.status(),
                crate::app::domain::markdown::FenceIndexStatus::Complete,
                "{fixture:?} {interaction:?}"
            );
            let tree = buffer.document().piece_tree();
            assert_eq!(
                index.frontier(),
                tree.line_index_at_offset(tree.len_chars()) + 1
            );
            let galley = active_view(app).layout_cache.newest().expect("galley");
            let heading = app.state.app_settings.editor_heading_color();
            assert!(
                galley
                    .job
                    .sections
                    .iter()
                    .any(|s| s.format.color == heading),
                "{fixture:?} {interaction:?}: headings are coloured"
            );
        }
    }
}
