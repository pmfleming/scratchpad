//! The fence index driven through the app and the analysis lane: the real
//! lane for tests that end once their scans have, and a held lane, whose
//! turns the test takes itself, for tests that look at a scan in progress.
use crate::app::app_state::ScratchpadApp;
use crate::app::app_state::test_support::test_app_with_tabs;
use crate::app::capacity_metrics;
use crate::app::domain::markdown::{
    FenceChar, FenceIndexStatus, FenceState, SavedTables, fence_marker,
};
use crate::app::domain::{BufferId, BufferState, LineEndingStyle, TextDocument, WorkspaceTab};
use crate::app::services::background_io::AnalysisLaneForTest;
use crate::app::services::chunk_store::ImportContext;
use crate::app::services::session_store::SessionStore;
use std::time::{Duration, Instant};

/// Fence state of every `\n`-separated line, computed line by line.
fn reference_states(text: &str) -> Vec<FenceState> {
    let mut open: Option<(FenceChar, usize)> = None;
    text.split('\n')
        .map(|line| {
            let marker = fence_marker(line);
            match (open, marker) {
                (None, Some(marker)) => {
                    open = Some((marker.marker, marker.length));
                    FenceState::Inside {
                        marker: marker.marker,
                        length: marker.length,
                    }
                }
                (Some((fence, length)), Some(marker)) if marker.closes(fence, length) => {
                    open = None;
                    FenceState::Inside {
                        marker: fence,
                        length,
                    }
                }
                (Some((marker, length)), _) => FenceState::Inside { marker, length },
                (None, None) => FenceState::Outside,
            }
        })
        .collect()
}

pub(super) fn markdown(lines: usize) -> String {
    const BLOCK: [&str; 8] = [
        "# Heading",
        "| a | b |",
        "```rust",
        "| not | a table |",
        "```",
        "~~~~",
        "```",
        "~~~~",
    ];
    let mut text = String::new();
    for line in 0..lines {
        text.push_str(BLOCK[line % BLOCK.len()]);
        text.push('\n');
    }
    text
}

/// An app with one untitled buffer `name` holding `text`, and its id.
fn note_app(root: &std::path::Path, name: &str, text: String) -> (ScratchpadApp, BufferId) {
    app_with_buffer(root, BufferState::new(name.into(), text, None))
}

/// Starts the index of `id` and drains the real lane until it reaches
/// `expected`.
fn run_to(app: &mut ScratchpadApp, id: BufferId, expected: FenceIndexStatus) {
    assert!(app.start_markdown_fence_index(id));
    assert!(
        pump_until(app, |app| status(app, id) == Some(expected)),
        "{expected:?}"
    );
}

fn app_with_buffer(root: &std::path::Path, buffer: BufferState) -> (ScratchpadApp, BufferId) {
    let id = buffer.id;
    (
        test_app_with_tabs(root, vec![WorkspaceTab::new(buffer)]),
        id,
    )
}

/// Drains the real lane's results until `done` holds. The deadline only
/// bounds a failing test; nothing is asserted about time. Tests on the real
/// lane end once the last batch of every scan they started has arrived (a
/// terminal status): the lane then has no job left and records no more
/// Markdown work, so none leaks past the metrics lock.
pub(super) fn pump_until(
    app: &mut ScratchpadApp,
    mut done: impl FnMut(&ScratchpadApp) -> bool,
) -> bool {
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        app.drain_background_io_results();
        if done(app) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    false
}

/// Holds the app's analysis lane: its requests wait for the test's turns,
/// and nothing runs between them.
pub(super) fn held_lane(app: &mut ScratchpadApp) -> AnalysisLaneForTest {
    AnalysisLaneForTest::new(app.state.background_io.tx.hold_analysis_lane_for_test())
}

/// One turn of the held lane, its results applied as the next frame would.
pub(super) fn turn(app: &mut ScratchpadApp, lane: &mut AnalysisLaneForTest) {
    for result in lane.turn() {
        app.apply_background_io_result(result);
    }
}

fn frontier(app: &ScratchpadApp, id: BufferId) -> usize {
    app.markdown_fence_index(id)
        .map_or(0, crate::app::domain::markdown::FenceIndex::frontier)
}

pub(super) fn status(app: &ScratchpadApp, id: BufferId) -> Option<FenceIndexStatus> {
    app.markdown_fence_index(id).map(|index| index.status())
}

pub(super) fn assert_matches(app: &ScratchpadApp, id: BufferId, text: &str) {
    let index = app.markdown_fence_index(id).unwrap();
    let expected = reference_states(text);
    assert_eq!(index.frontier(), expected.len());
    assert_eq!(
        index.states(0..expected.len()).collect::<Vec<_>>(),
        expected
    );
}

fn store_buffer(root: &std::path::Path, text: &str) -> (BufferState, SessionStore) {
    let path = root.join("doc.md");
    std::fs::write(&path, text).unwrap();
    let session = SessionStore::new(root.join("store-session"));
    let store = session.chunk_store_handle().unwrap();
    let (document, _) = TextDocument::import_utf8_file(
        &path,
        0,
        &ImportContext {
            store: Some(store.clone()),
            ..Default::default()
        },
    )
    .unwrap();
    session.flush_text_chunks().unwrap();
    store.set_limits(0, 0);
    let mut buffer = BufferState::new("doc.md".into(), String::new(), Some(path));
    *buffer.document_mut() = document;
    (buffer, session)
}

#[test]
fn nothing_runs_until_an_index_is_started() {
    let _guard = metrics_guard();
    let root = tempfile::tempdir().unwrap();
    let (mut app, id) = note_app(root.path(), "a.md", markdown(100));
    app.drain_background_io_results();
    assert!(app.markdown_fence_index(id).is_none());
    assert!(app.state.background_io.markdown_fences.get(id).is_none());
}

#[test]
fn the_lane_builds_the_index_and_counts_its_work() {
    let _guard = crate::app::capacity_metrics::metrics_test_guard();
    let root = tempfile::tempdir().unwrap();
    let text = markdown(40_000);
    let (mut app, id) = note_app(root.path(), "a.md", text.clone());
    let before = capacity_metrics::capacity_metrics_snapshot();
    run_to(&mut app, id, FenceIndexStatus::Complete);
    let after = capacity_metrics::capacity_metrics_snapshot();
    assert_matches(&app, id, &text);
    let work = after.markdown_work_since(&before);
    let count = |name| {
        work.iter()
            .find(|(found, _)| *found == name)
            .map_or(0, |(_, n)| *n)
    };
    assert!(count("markdown_fence_index_build_count") >= 1);
    assert_eq!(count("markdown_parse_count"), 40_001);
    assert_eq!(count("markdown_read_beyond_slice_bytes"), text.len() as u64);
    assert_eq!(count("markdown_table_locator_call_count"), 0);
}

#[test]
fn store_bound_buffers_are_scanned_through_fallible_reads() {
    let _guard = metrics_guard();
    let root = tempfile::tempdir().unwrap();
    let text = markdown(20_000).replace('\n', "\r\n");
    let (buffer, _session) = store_buffer(root.path(), &text);
    let (mut app, id) = app_with_buffer(root.path(), buffer);
    run_to(&mut app, id, FenceIndexStatus::Complete);
    assert_matches(&app, id, &text);
}

#[test]
fn a_read_failure_on_the_lane_stops_the_scan_without_panicking() {
    let _guard = metrics_guard();
    let root = tempfile::tempdir().unwrap();
    let text = markdown(20_000);
    let (buffer, _session) = store_buffer(root.path(), &text);
    buffer
        .document()
        .piece_tree()
        .inject_read_failure_for_test();
    let (mut app, id) = app_with_buffer(root.path(), buffer);
    run_to(&mut app, id, FenceIndexStatus::ReadFailed);
    let index = app.markdown_fence_index(id).unwrap();
    assert_eq!(index.frontier(), 0);
    assert_eq!(index.state_at(0), FenceState::Unknown);
}

/// A document of several scan steps (1 MiB each).
fn several_steps() -> String {
    markdown(400_000)
}

#[test]
fn cancelling_stops_the_lane_work() {
    let _guard = crate::app::capacity_metrics::metrics_test_guard();
    let root = tempfile::tempdir().unwrap();
    let (mut app, id) = note_app(root.path(), "big.md", several_steps());
    let mut lane = held_lane(&mut app);
    assert!(app.start_markdown_fence_index(id));
    turn(&mut app, &mut lane);
    assert!(frontier(&app, id) > 0);
    assert_eq!(lane.scans(), 1, "the scan has steps left");
    app.cancel_markdown_fence_index(id);
    assert!(app.markdown_fence_index(id).is_none());
    // The lane's next step notices: it drops the job and does no more
    // Markdown work for it.
    let before = capacity_metrics::capacity_metrics_snapshot();
    turn(&mut app, &mut lane);
    assert_eq!(lane.scans(), 0);
    let after = capacity_metrics::capacity_metrics_snapshot();
    assert_eq!(after.markdown_work_since(&before), Vec::new());
    assert!(app.markdown_fence_index(id).is_none());
}

#[test]
fn closing_the_tab_drops_the_index() {
    let _guard = metrics_guard();
    let root = tempfile::tempdir().unwrap();
    let (mut app, id) = note_app(root.path(), "big.md", several_steps());
    let mut lane = held_lane(&mut app);
    assert!(app.start_markdown_fence_index(id));
    app.tab_manager.tabs.as_mut_slice()[0] =
        WorkspaceTab::new(BufferState::new("other".into(), String::new(), None));
    // The first batch finds no document: the index goes, and the lane drops
    // the job at its next step.
    turn(&mut app, &mut lane);
    assert!(app.markdown_fence_index(id).is_none());
    turn(&mut app, &mut lane);
    assert_eq!(lane.scans(), 0);
}

#[test]
fn an_edit_that_adds_a_fence_resumes_the_scan_on_the_lane() {
    let _guard = metrics_guard();
    let root = tempfile::tempdir().unwrap();
    let text = markdown(5_000);
    let (mut app, id) = note_app(root.path(), "a.md", text);
    run_to(&mut app, id, FenceIndexStatus::Complete);
    let buffer = app.tab_manager.tabs.as_mut_slice()[0]
        .buffer_by_id_mut(id)
        .unwrap();
    buffer.document_mut().insert_direct(0, "```\n");
    let edited = buffer.document().extract_text();
    app.sync_markdown_fence_edits(id);
    assert_ne!(status(&app, id), Some(FenceIndexStatus::Complete));
    assert!(pump_until(&mut app, |app| status(app, id)
        == Some(FenceIndexStatus::Complete)));
    assert_matches(&app, id, &edited);
}

/// A request queued while a scan runs is answered at the lane's next turn,
/// after at most one more scan step, while the scan still has steps left.
#[test]
fn other_analysis_requests_are_answered_while_a_scan_runs() {
    // A large share of the global fence-index budget: exclusive, so no
    // other index is cut short by it.
    let _guard = crate::app::capacity_metrics::metrics_test_guard();
    let root = tempfile::tempdir().unwrap();
    let (mut app, id) = note_app(root.path(), "big.md", several_steps());
    let small = BufferState::new("small.txt".into(), "plain 😀".into(), None);
    let mut lane = held_lane(&mut app);
    assert!(app.start_markdown_fence_index(id));
    turn(&mut app, &mut lane);
    assert!(frontier(&app, id) > 0);
    app.queue_background_text_metadata_refresh(
        small.id,
        1,
        small.document_snapshot(),
        small.format.clone(),
    );
    assert!(app.state.background_io.has_pending_background_actions());
    turn(&mut app, &mut lane);
    assert!(
        !app.state.background_io.has_pending_background_actions(),
        "answered in one turn"
    );
    assert_eq!(status(&app, id), Some(FenceIndexStatus::Scanning));
    assert_eq!(lane.scans(), 1, "the scan did not have to finish first");
}

/// Lane scans record into the global Markdown counters; hold this so tests
/// that assert those counters (the Markdown-off goldens) never see the work.
pub(super) fn metrics_guard() -> crate::app::capacity_metrics::MetricsTestGuard {
    crate::app::capacity_metrics::markdown_work_guard()
}

#[test]
fn switching_markdown_on_and_off_starts_and_drops_the_index() {
    let _guard = metrics_guard();
    let root = tempfile::tempdir().unwrap();
    let text = markdown(2_000);
    let (mut app, id) = note_app(root.path(), "a.md", text.clone());
    app.tab_manager.session_dirty = false;
    app.set_buffer_markdown(id, true);
    assert!(app.tab_manager.session_dirty);
    assert!(pump_until(&mut app, |app| status(app, id)
        == Some(FenceIndexStatus::Complete)));
    assert_matches(&app, id, &text);
    app.set_buffer_markdown(id, false);
    assert!(app.markdown_fence_index(id).is_none());
    let buffer = app.tab_manager.tabs.as_slice()[0].buffer_by_id(id).unwrap();
    assert!(!buffer.markdown && !buffer.document().has_fence_edit_log());
}

#[test]
fn edits_made_outside_the_editor_reach_the_index_on_the_next_frame() {
    let _guard = metrics_guard();
    let root = tempfile::tempdir().unwrap();
    for store_bound in [false, true] {
        let text = markdown(3_000);
        let (buffer, _session) = if store_bound {
            let (buffer, session) = store_buffer(root.path(), &text);
            (buffer, Some(session))
        } else {
            (BufferState::new("a.md".into(), text, None), None)
        };
        let (mut app, id) = app_with_buffer(root.path(), buffer);
        app.set_buffer_markdown(id, true);
        assert!(pump_until(&mut app, |app| status(app, id)
            == Some(FenceIndexStatus::Complete)));
        let buffer = app.tab_manager.tabs.as_mut_slice()[0]
            .buffer_by_id_mut(id)
            .unwrap();
        let caret = crate::app::domain::CursorRange::default();
        buffer
            .replace_char_ranges_with_undo(&[(0..0, "```\n".into())], caret, caret)
            .unwrap();
        buffer.undo_last_text_operation().unwrap();
        buffer.redo_last_text_operation().unwrap();
        let edited = buffer.document().try_extract_text().unwrap();
        app.maintain_markdown_fence_indexes();
        assert!(pump_until(&mut app, |app| status(app, id)
            == Some(FenceIndexStatus::Complete)));
        assert_matches(&app, id, &edited);
    }
}

#[test]
fn a_closed_document_loses_its_index_on_the_next_frame() {
    let _guard = metrics_guard();
    let root = tempfile::tempdir().unwrap();
    let (mut app, id) = note_app(root.path(), "a.md", markdown(1_000));
    app.set_buffer_markdown(id, true);
    assert!(pump_until(&mut app, |app| status(app, id)
        == Some(FenceIndexStatus::Complete)));
    app.tab_manager.tabs.as_mut_slice()[0] =
        WorkspaceTab::new(BufferState::new("other".into(), String::new(), None));
    app.maintain_markdown_fence_indexes();
    assert!(app.markdown_fence_index(id).is_none());
    assert!(app.state.background_io.markdown_fences.is_empty());
}

#[test]
fn a_restored_document_with_the_flag_starts_its_index_when_drawn_not_before() {
    let _guard = metrics_guard();
    let root = tempfile::tempdir().unwrap();
    let mut buffer = BufferState::new("a.md".into(), markdown(1_000), None);
    buffer.markdown = true;
    buffer.is_loading_preview = true;
    let (mut app, id) = app_with_buffer(root.path(), buffer);
    // The scan this starts waits on the held lane: none of it runs.
    let _lane = held_lane(&mut app);
    app.maintain_markdown_fence_indexes();
    assert!(
        app.markdown_fence_index(id).is_none(),
        "nothing until drawn"
    );
    app.ensure_markdown_fence_index(id);
    assert!(app.markdown_fence_index(id).is_none(), "a preview waits");
    app.tab_manager.tabs.as_mut_slice()[0]
        .buffer_by_id_mut(id)
        .unwrap()
        .is_loading_preview = false;
    app.ensure_markdown_fence_index(id);
    assert!(app.markdown_fence_index(id).is_some());
}

fn buffer_mut(app: &mut ScratchpadApp, id: BufferId) -> &mut BufferState {
    app.tab_manager.tabs.as_mut_slice()[0]
        .buffer_by_id_mut(id)
        .unwrap()
}

/// Queues `text` at the start of the document on the preparation worker, as
/// a large paste is.
fn queue_paste(app: &mut ScratchpadApp, id: BufferId, text: &str) {
    let caret = crate::app::domain::CursorRange::default();
    assert!(buffer_mut(app, id).queue_text_preparation(
        vec![(0..0, text.to_owned())],
        caret,
        None,
        crate::app::domain::PieceSource::Paste,
        None,
    ));
}

/// The document of an app on its own temporary root: in memory, or imported
/// into the app's own chunk store, as an opened file is.
fn markdown_app(store_bound: bool, text: &str) -> (ScratchpadApp, BufferId, tempfile::TempDir) {
    let root = tempfile::tempdir().unwrap();
    let buffer = BufferState::new("a.md".into(), text.to_owned(), None);
    let (mut app, id) = app_with_buffer(root.path(), buffer);
    if store_bound {
        let path = root.path().join("doc.md");
        std::fs::write(&path, text).unwrap();
        let store = app.state.persistence.session_store.chunk_store_handle();
        let (mut document, _) = TextDocument::import_utf8_file(
            &path,
            0,
            &ImportContext {
                store: Some(store.unwrap()),
                ..Default::default()
            },
        )
        .unwrap();
        // An imported document starts on the platform's line ending; the
        // tests paste and expect `\n` on every platform.
        document.set_preferred_line_ending(LineEndingStyle::Lf);
        *buffer_mut(&mut app, id).document_mut() = document;
    }
    (app, id, root)
}

fn preparing(app: &ScratchpadApp, id: BufferId) -> bool {
    app.tab_manager.tabs.as_slice()[0]
        .buffer_by_id(id)
        .unwrap()
        .is_preparing_text()
}

/// Markdown switched off while a paste is prepared on the worker: the
/// installed text brings back no edit log, and later edits do no Markdown
/// work (the copy the worker edited was made while Markdown was on).
#[test]
fn switching_markdown_off_while_text_is_prepared_leaves_no_markdown_work() {
    let _guard = crate::app::capacity_metrics::metrics_test_guard();
    for store_bound in [false, true] {
        let (mut app, id, _root) = markdown_app(store_bound, &markdown(1_000));
        app.set_buffer_markdown(id, true);
        assert!(pump_until(&mut app, |app| status(app, id)
            == Some(FenceIndexStatus::Complete)));
        queue_paste(&mut app, id, &"| pasted | row |\n".repeat(64));
        app.set_buffer_markdown(id, false);
        app.queue_text_preparations();
        assert!(pump_until(&mut app, |app| !preparing(app, id)));
        assert!(buffer_mut(&mut app, id).text().starts_with("| pasted"));
        let before = capacity_metrics::capacity_metrics_snapshot();
        let caret = crate::app::domain::CursorRange::default();
        for typed in ["x", "\n", "```\n"] {
            buffer_mut(&mut app, id)
                .replace_char_ranges_with_undo(&[(0..0, typed.into())], caret, caret)
                .unwrap();
            app.maintain_markdown_fence_indexes();
        }
        let after = capacity_metrics::capacity_metrics_snapshot();
        crate::profile::assert_no_markdown_work(&before, &after, "editing after the switch-off");
        assert!(!buffer_mut(&mut app, id).document().has_fence_edit_log());
        assert!(app.state.background_io.markdown_fences.is_empty());
    }
}

/// Markdown switched on while a paste is prepared: the index started on the
/// text before the paste, and the installed text is scanned again from the
/// top.
#[test]
fn switching_markdown_on_while_text_is_prepared_rescans_the_installed_text() {
    let _guard = metrics_guard();
    for store_bound in [false, true] {
        let (mut app, id, _root) = markdown_app(store_bound, &markdown(1_000));
        queue_paste(&mut app, id, "```\n| in | code |\n");
        app.set_buffer_markdown(id, true);
        app.queue_text_preparations();
        assert!(pump_until(&mut app, |app| !preparing(app, id)));
        // The next frame catches the index up with the installed text.
        app.maintain_markdown_fence_indexes();
        assert!(pump_until(&mut app, |app| status(app, id)
            == Some(FenceIndexStatus::Complete)));
        let text = buffer_mut(&mut app, id).text();
        assert!(text.starts_with("```\n| in | code |\n"));
        assert_matches(&app, id, &text);
    }
}

/// Every line a fence line: each scan step publishes a full batch, faster
/// than a busy UI may apply them. Once two full batches wait, the lane runs
/// no scan step (it would still serve other requests) until they are
/// applied; then the scan carries on to the end.
#[test]
fn the_lane_runs_no_scan_step_while_its_batches_wait_for_the_ui() {
    // Half the global fence-index budget: exclusive, so no other index is
    // cut short by it.
    let _guard = crate::app::capacity_metrics::metrics_test_guard();
    let root = tempfile::tempdir().unwrap();
    let text = "```\n".repeat(400_000);
    let (mut app, id) = note_app(root.path(), "dense.md", text.clone());
    let mut lane = held_lane(&mut app);
    assert!(app.start_markdown_fence_index(id));
    let mut waiting = lane.turn();
    waiting.extend(lane.turn());
    assert_eq!(waiting.len(), 2, "two full batches");
    assert!(lane.turn().is_empty(), "no scan step while they wait");
    assert_eq!(lane.scans(), 1, "the scan is kept, not dropped");
    for result in waiting {
        app.apply_background_io_result(result);
    }
    while lane.scans() > 0 {
        let results = lane.turn();
        assert!(!results.is_empty(), "every turn steps once the UI keeps up");
        for result in results {
            app.apply_background_io_result(result);
        }
    }
    assert_eq!(status(&app, id), Some(FenceIndexStatus::Complete));
    assert_matches(&app, id, &text);
}

/// Edits made while the saved tables are looked for move them along, and what
/// the user chooses meanwhile stays.
#[test]
fn edits_during_the_search_for_saved_tables_are_followed() {
    let _guard = metrics_guard();
    let root = tempfile::tempdir().unwrap();
    let table = "| a | b |\n|---|---|\n| 1 | 2 |\n\n";
    // The first batch ends well before the text does.
    let prose = "Some words.\n".repeat(200_000);
    let mut buffer = BufferState::new("a.md".into(), format!("{table}{table}{prose}"), None);
    buffer.markdown = true;
    buffer.tables = SavedTables::from_json(
        r#"[{"line":0,"wrap":true,"shares":[null,0.25]},{"line":4,"wrap":true}]"#,
    );
    let (mut app, id) = app_with_buffer(root.path(), buffer);
    let mut lane = held_lane(&mut app);
    app.ensure_markdown_fence_index(id);
    let mut results = Vec::new();
    while results.is_empty() {
        results = lane.turn();
    }
    let document = buffer_mut(&mut app, id).document_mut();
    let end = document.piece_tree().len_chars();
    document.insert_direct(end, "More\n");
    app.maintain_markdown_fence_indexes();
    let fences = &mut app.state.background_io.markdown_fences;
    fences.get_mut(id).unwrap().views_mut().set_wrap(4, false);
    for result in results {
        app.apply_background_io_result(result);
    }
    let fences = &mut app.state.background_io.markdown_fences;
    let views = fences.get_mut(id).unwrap().views();
    let wrap = |line| views.get(line).and_then(|view| view.wrap());
    assert_eq!((wrap(0), wrap(4)), (Some(true), Some(false)));
    while lane.scans() > 0 {
        for result in lane.turn() {
            app.apply_background_io_result(result);
        }
    }
}
