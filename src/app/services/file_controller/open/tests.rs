use super::{FileController, LoadedPathResult, OpenBatchSummary, ScratchpadApp};
use crate::app::app_state::test_support::{
    close_tab, disk_buffer, loaded_buffer, split_tab, test_app_with_tabs, wait_for_background_io,
    write_file,
};
use crate::app::domain::{BufferState, WorkspaceTab};
use crate::app::services::file_service::FileService;
use std::path::{Path, PathBuf};

/// Buffers anywhere in the app whose path is `path`.
fn open_path_count(app: &ScratchpadApp, path: &Path) -> usize {
    let tabs = app.tab_manager.tabs.as_slice();
    let paths = tabs
        .iter()
        .flat_map(|tab| tab.buffers())
        .filter_map(|b| b.path.as_deref());
    paths
        .filter(|candidate| crate::app::paths_match(candidate, path))
        .count()
}

/// An app in `root` with one untitled tab.
fn untitled_app(root: &Path) -> ScratchpadApp {
    test_app_with_tabs(root, vec![WorkspaceTab::untitled()])
}

/// `count` files `{prefix}_{i}.txt` in `root` holding `text(i)`.
fn files(root: &Path, prefix: &str, count: usize, text: impl Fn(usize) -> String) -> Vec<PathBuf> {
    (0..count)
        .map(|i| write_file(root, &format!("{prefix}_{i}.txt"), &text(i)))
        .collect()
}

fn active_buffer(app: &ScratchpadApp) -> &BufferState {
    app.tab_manager.active_tab().unwrap().active_buffer()
}

const LARGE: &str = "first visible then fully hydrated";

#[test]
fn open_selected_paths_async_deduplicates_pending_path() {
    let directory = tempfile::tempdir().unwrap();
    let path = write_file(directory.path(), "opened.txt", "opened");
    let mut app = untitled_app(directory.path());
    FileController::open_selected_paths_async(&mut app, vec![path.clone()]);
    FileController::open_selected_paths_async(&mut app, vec![path.clone()]);
    wait_for_background_io(&mut app);
    assert_eq!(open_path_count(&app, &path), 1);
    assert!(app.state.pending_open_file_paths.is_empty());
}

#[test]
fn opening_hard_link_aliases_reserves_only_one_document() {
    let root = tempfile::tempdir().unwrap();
    let original = write_file(root.path(), "original", "shared");
    let alias = root.path().join("alias");
    std::fs::hard_link(&original, &alias).unwrap();
    let mut app = untitled_app(root.path());
    FileController::open_selected_paths_async(&mut app, vec![original.clone(), alias]);
    wait_for_background_io(&mut app);
    assert_eq!(open_path_count(&app, &original), 1);
    assert!(app.state.pending_open_file_paths.is_empty());
}

#[cfg(unix)]
#[test]
fn pending_reservation_releases_original_spelling_after_symlink_change() {
    let root = tempfile::tempdir().unwrap();
    let a = write_file(root.path(), "a", "a");
    let b = write_file(root.path(), "b", "b");
    let link = root.path().join("link");
    std::os::unix::fs::symlink(&a, &link).unwrap();
    let mut app = untitled_app(root.path());
    assert!(FileController::reserve_pending_open_path(&mut app, &link));
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&b, &link).unwrap();
    FileController::release_pending_open_path(&mut app, &link);
    assert!(app.state.pending_open_file_paths.is_empty());
    assert!(FileController::reserve_pending_open_path(&mut app, &link));
}

#[test]
fn large_file_stages_first_visible_window_before_background_hydration() {
    let directory = tempfile::tempdir().unwrap();
    let path = write_file(directory.path(), "large.txt", LARGE);
    let mut app = untitled_app(directory.path());
    FileController::open_selected_paths_async(&mut app, vec![path]);
    let preview = active_buffer(&app);
    assert_eq!(preview.text(), "first vi");
    assert!(preview.is_loading_preview);
    wait_for_background_io(&mut app);
    let hydrated = active_buffer(&app);
    assert_eq!(hydrated.text(), LARGE);
    assert!(!hydrated.is_loading_preview);
}

#[test]
fn cold_batch_reopening_both_paths_of_a_split_installs_each_document_once() {
    use crate::app::services::session_store::activity::ActivityKind;
    use crate::app::services::session_store::{CapturedClosedTab, SessionPersistRequest};
    let root = tempfile::tempdir().unwrap();
    let paths = files(root.path(), "cold", 4, |_| "one".into());
    let mut app = untitled_app(root.path());
    let (first, second) = (loaded_buffer(&paths[0]), loaded_buffer(&paths[1]));
    let ids = [first.temp_id.clone(), second.temp_id.clone()];
    let (split, _) = split_tab(first, second);
    let mut save = SessionPersistRequest::capture(app.tab_manager.tabs.as_slice(), 0, 16.0, false);
    save.closed_tabs
        .push(CapturedClosedTab::capture(&split, None));
    let store = &app.state.persistence.session_store;
    store.persist_request(save).unwrap();
    FileController::open_paths(&mut app, paths);
    wait_for_background_io(&mut app);
    let tabs = app.tab_manager.tabs.as_slice();
    for id in ids {
        let buffers = tabs.iter().flat_map(|tab| tab.buffers());
        assert_eq!(buffers.filter(|buffer| buffer.temp_id == id).count(), 1);
    }
    let activity = &app.state.persistence.pending_activity;
    let opened = activity
        .iter()
        .filter(|event| event.kind == ActivityKind::Opened);
    assert_eq!(opened.count(), 4);
}

#[test]
fn closing_a_loading_preview_cancels_its_open_without_recording_lifecycle_activity() {
    let root = tempfile::tempdir().unwrap();
    let path = write_file(root.path(), "large.txt", LARGE);
    let mut app = untitled_app(root.path());
    FileController::open_selected_paths_async(&mut app, vec![path.clone()]);
    assert!(active_buffer(&app).is_loading_preview);
    let index = app.tab_manager.active_tab_index;
    close_tab(&mut app, index);
    wait_for_background_io(&mut app);
    assert!(app.tab_manager.find_tab_by_path(&path).is_none());
    assert!(app.state.persistence.pending_activity.is_empty());
    let store = &app.state.persistence.session_store;
    assert!(store.timeline_rows_for_test().is_empty());
}

#[test]
fn large_open_batch_hydrates_most_recent_tab_in_background() {
    let directory = tempfile::tempdir().unwrap();
    let count = super::LAZY_OPEN_BATCH_THRESHOLD;
    let paths = files(directory.path(), "lazy", count, |i| format!("loaded {i}"));
    let mut app = untitled_app(directory.path());
    FileController::open_selected_paths_async(&mut app, paths.clone());
    // The callback queues I/O; selected text arrives when the background load completes.
    wait_for_background_io(&mut app);
    let active_index = app.tab_manager.active_tab_index;
    let active = app.tab_manager.tabs.as_slice()[active_index].active_buffer();
    assert_eq!(active.text(), format!("loaded {}", paths.len() - 1));
    wait_for_background_io(&mut app);
    assert!(app.state.pending_open_file_paths.is_empty());
    assert_eq!(app.tab_manager.cold_session_tabs().len(), paths.len() - 1);
    let names = |paths: Vec<&PathBuf>| -> Vec<_> {
        paths
            .iter()
            .map(|path| path.file_name().unwrap().to_owned())
            .collect()
    };
    let tabs = app.tab_manager.tabs.as_slice();
    let installed = tabs
        .iter()
        .filter_map(|tab| tab.active_buffer().path.as_ref());
    assert_eq!(names(installed.collect()), names(paths.iter().collect()));
    assert_eq!(
        app.tab_manager.active_tab_index,
        app.tab_manager.tabs.len() - 1
    );
}

/// Where the opened file already is when its load result arrives.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Opened {
    /// Nowhere: the result opens a new tab.
    New,
    /// In a split second tab, loaded.
    Existing,
    /// In a split second tab, as a loading preview.
    Preview,
}

/// The app's second tab, split, holding `buffer` with a display snapshot
/// and anchored cursor in its active view.
fn install_split(app: &mut ScratchpadApp, buffer: crate::app::domain::BufferState) {
    let mut tab = WorkspaceTab::new(buffer);
    tab.split_active_view(crate::app::domain::SplitAxis::Vertical)
        .unwrap();
    let view_id = tab.layout.active_view_id;
    let (buffer, view) = tab.buffer_and_view_mut(view_id).unwrap();
    view.set_cursor_range_anchored(buffer, crate::app::domain::CursorRange::default());
    view.latest_display_snapshot_revision = Some(buffer.document_revision());
    app.tab_manager
        .set_tabs(vec![WorkspaceTab::untitled(), tab], 0);
}

/// Checks the tab the result installed or kept: active, the one buffer of
/// the path, `expected` fully loaded; an existing buffer keeps its id and
/// split, a preview's views drop their stale display state.
fn assert_installed(
    app: &mut ScratchpadApp,
    path: &std::path::Path,
    (opened, original_id, expected): (Opened, u64, &str),
) {
    assert_eq!(app.tab_manager.active_tab_index, 1, "{opened:?}");
    assert_eq!(open_path_count(app, path), 1, "{opened:?}");
    let tab = app.tab_manager.active_tab_mut().unwrap();
    let buffer = tab.active_buffer();
    assert_eq!(buffer.text(), expected, "{opened:?}");
    assert!(!buffer.is_loading_preview, "{opened:?}");
    assert!(!buffer.text_metadata_refresh_needed(), "{opened:?}");
    if opened != Opened::New {
        assert_eq!(buffer.id, original_id, "{opened:?}");
        assert_eq!(tab.layout.views.len(), 2, "{opened:?}");
    }
    if opened == Opened::Preview {
        for view in &mut tab.layout.views {
            assert!(view.latest_display_snapshot_revision.is_none());
            assert!(view.take_runtime_anchors_for_release().is_empty());
        }
    }
}

#[test]
fn open_results_preserve_identity_release_reservations_and_handle_failures() {
    // (opened, load succeeds, opened/duplicate/failure counts, tabs, text)
    for (opened, succeeds, counts, tab_count, expected_text) in [
        (Opened::New, true, (1, 0, 0), 2, Some("loaded")),
        (Opened::New, false, (0, 0, 1), 1, None),
        (Opened::Existing, false, (0, 1, 0), 2, Some("original")),
        (Opened::Preview, true, (1, 0, 0), 2, Some("loaded")),
        (Opened::Preview, false, (0, 0, 1), 1, None),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let path = write_file(directory.path(), "opened.txt", "loaded");
        let mut app = untitled_app(directory.path());
        let mut buffer = disk_buffer(&path, "original");
        buffer.is_loading_preview = opened == Opened::Preview;
        let original_id = buffer.id;
        if opened != Opened::New {
            install_split(&mut app, buffer);
        }
        let key = crate::app::CanonicalPathKey::from_path(&path);
        app.state.pending_open_file_paths.insert(key);
        let mut loaded = disk_buffer(&path, "loaded");
        loaded.refresh_text_metadata_after_operation(None);
        let result = LoadedPathResult {
            missing: false,
            retained_tab: None,
            disk_state: FileService::read_disk_state(&path).ok(),
            result: if succeeds {
                Ok(loaded)
            } else {
                Err("load failed".into())
            },
            path: path.clone(),
        };
        let mut summary = OpenBatchSummary::default();
        let mut open_files = crate::app::domain::OpenFileAliases::default();
        FileController::process_open_tab_result(&mut app, &mut open_files, &mut summary, result);
        let found = (
            summary.opened_count,
            summary.duplicate_count,
            summary.failure_count,
        );
        assert_eq!(found, counts, "{opened:?}");
        assert!(app.state.pending_open_file_paths.is_empty(), "{opened:?}");
        assert_eq!(
            app.tab_manager.tabs.as_slice().len(),
            tab_count,
            "{opened:?}"
        );
        wait_for_background_io(&mut app);
        if let Some(expected) = expected_text {
            assert_installed(&mut app, &path, (opened, original_id, expected));
        }
    }
}

#[test]
fn persisting_large_file_preview_keeps_retained_identity_and_history() {
    use crate::app::services::{session_manager, session_store::RetainedTarget};
    let root = tempfile::tempdir().unwrap();
    let path = write_file(root.path(), "large.txt", LARGE);
    let tabs = vec![WorkspaceTab::new(disk_buffer(&path, LARGE))];
    let mut app = test_app_with_tabs(root.path(), tabs);
    let id = active_buffer(&app).temp_id.clone();
    let store = app.state.persistence.session_store.clone();
    session_manager::persist_session_now(&mut app).unwrap();
    app.tab_manager.set_tabs(vec![], 0);
    session_manager::persist_session_now(&mut app).unwrap();
    FileController::open_selected_paths_async(&mut app, vec![path.clone()]);
    let preview_id = active_buffer(&app).temp_id.clone();
    session_manager::persist_session_now(&mut app).unwrap();
    let retained = store.reopen_path_with_claimed(&path, &[]).unwrap().unwrap();
    let buffer = retained.active_buffer();
    assert_eq!(buffer.temp_id, id);
    assert_eq!(buffer.name, "large.txt");
    assert!(!buffer.document().history_entries().is_empty());
    let preview = RetainedTarget::Document(preview_id);
    assert!(store.reopen_target(preview, &[]).is_err());
    wait_for_background_io(&mut app);
    assert_eq!(active_buffer(&app).temp_id, id);
}

#[test]
fn unavailable_store_opens_single_files_and_large_batches_from_disk() {
    for restore_failed in [false, true] {
        for count in [1, super::LAZY_OPEN_BATCH_THRESHOLD] {
            let root = tempfile::tempdir().unwrap();
            std::fs::write(root.path().join("session"), "unavailable").unwrap();
            let paths = files(root.path(), "file", count, |i| format!("body {i}"));
            let mut app = untitled_app(root.path());
            assert!(app.state.persistence.session_store.writes_blocked());
            app.state.persistence.session_restore_failed = restore_failed;
            FileController::open_selected_paths_async(&mut app, paths.clone());
            wait_for_background_io(&mut app);
            assert!(app.tab_manager.cold_session_tabs().is_empty());
            for (i, path) in paths.iter().enumerate() {
                let (index, view) = app.tab_manager.find_tab_by_path(path).unwrap();
                let tab = &app.tab_manager.tabs.as_slice()[index];
                let text = tab.buffer_for_view(view).unwrap().text();
                assert_eq!(text, format!("body {i}"));
            }
            assert!(app.state.pending_open_file_paths.is_empty());
        }
    }
}

/// A stored split can bring a file along that nobody asked for. In a batch of
/// unloaded tabs it is left to the tab that has it, waiting in the same batch
/// or open, under whatever name, and the split keeps its text without a file.
#[test]
fn a_cold_split_does_not_bring_a_second_owner_of_a_file_in_its_batch() {
    let root = tempfile::tempdir().unwrap();
    let paths = files(root.path(), "file", 4, |i| format!("text {i}"));
    let [open_link, queued_link] = [("open", 0), ("queued", 1)].map(|(name, of)| {
        let link = root.path().join(name);
        std::fs::hard_link(&paths[of], &link).unwrap();
        link
    });
    let open = WorkspaceTab::new(loaded_buffer(&paths[0]));
    let mut app = test_app_with_tabs(root.path(), vec![open]);
    let store = app.state.persistence.session_store.clone();
    let shell = |path: &Path, tab: WorkspaceTab| super::ColdFileShellResult {
        path: path.to_owned(),
        result: Ok(store.cold_tab_from_imported(&tab)),
    };
    let split = |asked: &Path, brought: &Path| {
        let (tab, _) = split_tab(loaded_buffer(asked), loaded_buffer(brought));
        shell(asked, tab)
    };
    let shells = vec![
        shell(&paths[1], WorkspaceTab::new(loaded_buffer(&paths[1]))),
        split(&paths[2], &queued_link),
        split(&paths[3], &open_link),
    ];
    let action = crate::app::app_state::PendingOpenTabsAction {
        accumulator: OpenBatchSummary::default(),
        or_new: false,
    };
    FileController::apply_async_cold_file_shells_result(&mut app, action, shells, None);
    assert_eq!(app.tab_manager.tabs.len(), 4);
    for path in &paths {
        assert_eq!(open_path_count(&app, path), 1, "{path:?}");
    }
    for (tab, text) in [(2, "text 1"), (3, "text 0")] {
        let unloaded = &app.tab_manager.cold_session_tabs()[&tab];
        let detached: Vec<_> = unloaded
            .buffers
            .iter()
            .filter(|buffer| buffer.path.is_none())
            .map(|buffer| buffer.temp_id.clone())
            .collect();
        assert_eq!(detached.len(), 1);
        assert!(app.hydrate_tab_if_needed(tab));
        let mut buffers = app.tab_manager.tabs[tab].buffers();
        let kept = buffers
            .find(|buffer| buffer.temp_id == detached[0])
            .unwrap();
        assert_eq!(kept.text(), text);
        assert!(kept.path.is_none() && kept.is_dirty);
    }
}

/// A stored split whose two files have since become one keeps both texts and
/// one owner of the file.
#[test]
fn an_archive_with_one_file_under_two_names_gets_one_owner() {
    let root = tempfile::tempdir().unwrap();
    let path = write_file(root.path(), "a", "first");
    let link = root.path().join("b");
    std::fs::hard_link(&path, &link).unwrap();
    let (archive, _) = split_tab(disk_buffer(&path, "first"), disk_buffer(&link, "second"));
    let mut app = untitled_app(root.path());
    assert!(crate::app::app_state::workspace::lifecycle::install_archive(&mut app, archive));
    assert_eq!(open_path_count(&app, &path), 1);
    let tab = app.tab_manager.active_tab().unwrap();
    let mut texts: Vec<_> = tab.buffers().map(BufferState::text).collect();
    texts.sort();
    assert_eq!(texts, ["first", "second"]);
}

#[test]
fn a_large_file_that_fails_to_load_leaves_the_documents_beside_it_open() {
    use crate::app::app_state::test_support::{test_app_with_tabs, wait_for_background_io};
    use crate::app::commands::{AppCommand, WorkspaceCommand, handle_command};
    let root = tempfile::tempdir().unwrap();
    let mut note = BufferState::new("note".into(), "only here".into(), None);
    note.is_dirty = true;
    let note_id = note.id;
    let mut app = test_app_with_tabs(root.path(), vec![WorkspaceTab::new(note)]);
    let path = root.path().join("large.txt");
    std::fs::write(&path, "first visible then fully hydrated").unwrap();
    let (held, lane) = app.state.background_io.tx.hold_path_lane_for_test();
    FileController::open_paths_async(&mut app, vec![path.clone()]);
    let combine = WorkspaceCommand::CombineTabIntoTab {
        source_index: 1,
        target_index: 0,
    };
    handle_command(&mut app, AppCommand::Workspace(combine));
    assert_eq!(app.tab_manager.tabs.len(), 1);
    assert_eq!(app.tab_manager.tabs[0].buffers().count(), 2);

    std::fs::remove_file(path).unwrap();
    let lanes = &mut app.state.background_io.tx;
    lanes.release_path_lane_for_test(&held, &lane);
    wait_for_background_io(&mut app);

    let tab = &app.tab_manager.tabs[0];
    assert_eq!(tab.layout.leaf_count(), 1);
    assert_eq!(tab.active_buffer().id, note_id);
    assert_eq!(tab.active_buffer().text(), "only here");
}
