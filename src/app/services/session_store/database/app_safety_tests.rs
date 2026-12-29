use super::super::SessionStore;
use crate::app::app_state::{
    ScratchpadApp,
    test_support::{
        close_input, close_tab, close_view, logic, note, split_tab, test_app,
        wait_for_background_io,
    },
};
use crate::app::domain::WorkspaceTab;
use crate::app::services::{session_manager, settings_store::SettingsStore};
use crate::app::startup::StartupOptions;
use eframe::egui;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn tabs() -> Vec<WorkspaceTab> {
    ["healthy", "damaged"]
        .into_iter()
        .map(|text| WorkspaceTab::new(note(text, text)))
        .collect()
}

/// The app started on `store`, with its settings in `root`.
fn app_on(store: SessionStore, root: &Path) -> ScratchpadApp {
    let settings = SettingsStore::new(root.join("settings"));
    ScratchpadApp::with_stores_and_startup(store, settings, StartupOptions::default())
}

/// A session in `root/session` holding `tabs`, then changed by `sql` and
/// checkpointed as another build would leave it; the session directory and
/// the database file's bytes.
fn session_changed_by(root: &Path, tabs: &[WorkspaceTab], sql: &str) -> (PathBuf, Vec<u8>) {
    let session_root = root.join("session");
    let store = SessionStore::new(session_root.clone());
    store.persist(tabs, 0, 16.0, false).unwrap();
    store.exec_and_checkpoint_for_test(sql);
    drop(store);
    let bytes = std::fs::read(session_root.join("session.db")).unwrap();
    (session_root, bytes)
}

#[test]
fn failed_blocking_restore_cannot_erase_healthy_tabs_after_quarantine() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path().join("session"));
    let tabs = tabs();
    store.persist(&tabs, 0, 16.0, false).unwrap();
    let id = tabs[1].active_buffer().temp_id.clone();
    store.exec_for_test(&format!(
        "UPDATE document_pieces SET body=x'00' WHERE id='{id}'"
    ));
    let mut app = app_on(store.clone(), root.path());
    assert!(app.state.persistence.session_restore_failed);
    // The DB still permits healthy streaming clients to save. The fallback app must not.
    assert!(!store.writes_blocked());
    app.tab_manager.mark_session_dirty();
    save_on_time(&mut app);
    assert!(!app.state.background_io.has_pending_persist());
    session_manager::persist_session_now(&mut app).unwrap();
    drop(app); // default drop persistence is enabled
    for (table, rows) in [("tabs", 2), ("document_pieces", 2), ("quarantine", 1)] {
        let count = store.integer_for_test(&format!("SELECT count(*) FROM {table}"));
        assert_eq!(count, rows, "{table}");
    }
    let restored = store.load_startup_visible().unwrap().unwrap();
    assert_eq!(restored.tabs[0].active_buffer().text(), "healthy");
}

/// The disk was full only while the session was read, so the store is healthy.
#[test]
fn a_session_that_was_not_restored_is_warned_of_until_a_new_one_is_started() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path().join("session"));
    store.persist(&tabs(), 0, 16.0, false).unwrap();
    let mut app = app_on(store, root.path());
    let warning = |app: &mut ScratchpadApp| {
        session_manager::poll_storage_health(app);
        let warning = app.state.persistence.storage.warning.as_ref();
        warning.map(|warning| (warning.message.clone(), warning.unavailable))
    };
    assert_eq!(warning(&mut app), None);

    app.state.persistence.session_restore_failed = true;
    assert!(!app.state.persistence.session_store.storage_unavailable());
    for _ in 0..3 {
        let (message, can_start) = warning(&mut app).expect("a lasting warning");
        assert!(message.starts_with("Session not saving."), "{message}");
        assert!(can_start);
    }
    app.tab_manager
        .set_tabs(vec![WorkspaceTab::new(note("new", "new"))], 0);
    session_manager::start_new_session(&mut app, &egui::Context::default());
    wait_for_reset(&mut app);
    let (backup, _) = reset_backup(&app);
    assert!(backup.join("session.db").exists());
    assert!(!app.state.persistence.session_restore_failed);
    assert_eq!(warning(&mut app), None);
    app.tab_manager.mark_session_dirty();
    save_on_time(&mut app);
    wait_for_background_io(&mut app);
    let saved = app.state.persistence.session_store.load().unwrap().unwrap();
    assert_eq!(saved.tabs.len(), 1);
    assert_eq!(saved.tabs[0].active_buffer().text(), "new");
    std::fs::remove_dir_all(backup).unwrap();
}

/// What the app does for the session in the first frame after its interval.
fn save_on_time(app: &mut ScratchpadApp) {
    app.state.persistence.last_session_persist = Instant::now()
        .checked_sub(std::time::Duration::from_secs(2))
        .unwrap();
    session_manager::maybe_persist_session(app, &egui::Context::default());
}

#[test]
fn a_blocked_store_is_asked_to_save_once_and_a_new_session_saves_again() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path().join("session"));
    let mut app = app_on(store.clone(), root.path());
    app.tab_manager.set_tabs(tabs(), 0);
    store.block_writes_for_test();
    app.tab_manager.mark_session_dirty();
    save_on_time(&mut app);
    assert!(app.state.background_io.has_pending_persist(), "tried once");
    wait_for_background_io(&mut app);
    let status = app.state.status.current.as_ref().unwrap();
    assert!(status.detail.as_ref().unwrap().contains("not enough space"));

    app.tab_manager.mark_session_dirty();
    save_on_time(&mut app);
    assert!(!app.state.background_io.has_pending_persist(), "no use");
    assert!(app.tab_manager.session_dirty, "still not saved");

    session_manager::start_new_session(&mut app, &egui::Context::default());
    wait_for_reset(&mut app);
    let (backup, _) = reset_backup(&app);
    app.tab_manager.mark_session_dirty();
    save_on_time(&mut app);
    assert!(app.state.background_io.has_pending_persist(), "a new store");
    wait_for_background_io(&mut app);
    assert!(!app.tab_manager.session_dirty);
    std::fs::remove_dir_all(backup).unwrap();
}

#[test]
fn a_save_that_failed_is_tried_again_after_a_while_until_it_succeeds() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path().join("session"));
    let mut app = app_on(store.clone(), root.path());
    app.tab_manager.set_tabs(tabs(), 0);
    store.exec_for_test("CREATE TRIGGER refuse BEFORE INSERT ON documents BEGIN SELECT RAISE(ABORT, 'no room'); END;");
    let pending = |app: &ScratchpadApp| app.state.background_io.has_pending_persist();
    app.tab_manager.mark_session_dirty();
    save_on_time(&mut app);
    wait_for_background_io(&mut app);
    assert!(app.tab_manager.session_dirty && !store.writes_blocked());
    save_on_time(&mut app);
    assert!(!pending(&app), "not at once");

    store.exec_for_test("DROP TRIGGER refuse");
    let failed = &mut app.state.persistence.save_failed_at;
    *failed = failed
        .unwrap()
        .checked_sub(std::time::Duration::from_secs(5));
    save_on_time(&mut app);
    assert!(pending(&app), "after a while");
    wait_for_background_io(&mut app);
    assert!(!app.tab_manager.session_dirty);
    assert_eq!(app.state.persistence.save_failed_at, None);
    assert_eq!(store.load().unwrap().unwrap().tabs.len(), 2);
}

#[test]
fn incompatible_session_requires_explicit_reset_then_saves_and_restarts() {
    let root = tempfile::tempdir().unwrap();
    let (session_root, previous) =
        session_changed_by(root.path(), &tabs(), "PRAGMA user_version=9");
    let source = root.path().join("user-note.txt");
    std::fs::write(&source, "saved text").unwrap();
    let mut app = app_on(SessionStore::new(session_root.clone()), root.path());
    assert!(app.state.persistence.session_restore_failed);
    assert!(app.state.dialogs.status_history.is_open());
    let status = app.state.status.current.as_ref().unwrap();
    assert!(status.detail.as_ref().unwrap().contains("version 9"));
    assert_eq!(
        std::fs::read(session_root.join("session.db")).unwrap(),
        previous
    );
    app.tab_manager.set_tabs(tabs(), 0);
    let ctx = egui::Context::default();
    session_manager::start_new_session(&mut app, &ctx);
    assert!(app.state.persistence.session_reset.is_some());
    // Closing cannot terminate the backup or lose edits made during the reset.
    crate::app::app_state::frame::request_exit(&mut app, &ctx);
    assert!(!app.state.window.close_in_progress);
    app.tab_manager.tabs.as_mut_slice()[0]
        .active_buffer_mut()
        .replace_text("new edits".into());
    wait_for_reset(&mut app);
    assert!(!app.state.persistence.session_restore_failed);
    assert!(!app.state.persistence.session_store.writes_blocked());
    let (backup, detail) = reset_backup(&app);
    assert_eq!(std::fs::read(backup.join("session.db")).unwrap(), previous);
    assert!(detail.contains("temporary-file cleanup"));
    let output = logic(&mut app, &ctx, &close_input());
    assert!(
        output.viewport_commands[&egui::ViewportId::ROOT].contains(&egui::ViewportCommand::Close)
    );
    assert!(app.state.window.close_in_progress);
    assert!(!app.state.persistence.persist_session_on_drop);
    drop(app);
    assert_eq!(std::fs::read_to_string(source).unwrap(), "saved text");
    let restored = SessionStore::new(session_root).load().unwrap().unwrap();
    assert_eq!(restored.tabs.len(), 2);
    assert_eq!(restored.tabs[0].active_buffer().text(), "new edits");
    std::fs::remove_dir_all(backup).unwrap();
}

/// The backup directory a completed reset reported, and the full status detail.
fn reset_backup(app: &ScratchpadApp) -> (std::path::PathBuf, String) {
    let status = app.state.status.current.as_ref().unwrap();
    let detail = status.detail.clone().unwrap();
    let first = detail.lines().next().unwrap();
    let backup = first.strip_prefix("Previous session moved to: ").unwrap();
    (backup.into(), detail)
}

fn wait_for_reset(app: &mut ScratchpadApp) {
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    while app.state.persistence.session_reset.is_some() && Instant::now() < deadline {
        session_manager::poll_session_reset(app);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(app.state.persistence.session_reset.is_none());
}

#[test]
fn failed_reset_keeps_saving_paused_and_can_be_retried() {
    let root = tempfile::tempdir().unwrap();
    let session_root = root.path().join("session");
    std::fs::write(&session_root, "blocked directory").unwrap();
    let mut app = app_on(SessionStore::new(session_root.clone()), root.path());
    let ctx = egui::Context::default();
    session_manager::start_new_session(&mut app, &ctx);
    wait_for_reset(&mut app);
    assert!(app.state.persistence.session_restore_failed);
    let status = app.state.status.current.as_ref().unwrap();
    assert!(status.text.contains("try again"));
    assert_eq!(
        std::fs::read_to_string(&session_root).unwrap(),
        "blocked directory"
    );
    std::fs::remove_file(&session_root).unwrap();
    session_manager::start_new_session(&mut app, &ctx);
    wait_for_reset(&mut app);
    assert!(!app.state.persistence.session_restore_failed);
    std::fs::remove_dir_all(reset_backup(&app).0).unwrap();
}

#[test]
fn a_start_chosen_during_file_operations_runs_when_they_finish() {
    let root = tempfile::tempdir().unwrap();
    let (session_root, _) = session_changed_by(root.path(), &tabs(), "PRAGMA user_version=9");
    let mut app = app_on(SessionStore::new(session_root), root.path());
    let ctx = egui::Context::default();
    app.state.persistence.close_in_flight = true;
    session_manager::start_new_session(&mut app, &ctx);
    assert!(app.state.persistence.session_reset.is_none());
    assert!(app.state.persistence.session_start_requested);
    session_manager::start_requested_session(&mut app, &ctx);
    assert!(app.state.persistence.session_reset.is_none());
    app.state.persistence.close_in_flight = false;
    session_manager::start_requested_session(&mut app, &ctx);
    assert!(!app.state.persistence.session_start_requested);
    wait_for_reset(&mut app);
    assert!(!app.state.persistence.session_restore_failed);
    std::fs::remove_dir_all(reset_backup(&app).0).unwrap();
}

#[test]
fn final_split_view_close_retains_latest_text_and_rolls_back_before_removing_the_view() {
    let root = tempfile::tempdir().unwrap();
    let mut app = test_app(root.path());
    let (tab, view) = split_tab(note("first", "first"), note("second", "latest unsaved"));
    let id = tab.buffer_for_view(view).unwrap().temp_id.clone();
    app.tab_manager.set_tabs(vec![tab], 0);
    let store = app.state.persistence.session_store.clone();
    store.exec_for_test("CREATE TRIGGER refuse_view_archive BEFORE INSERT ON closed_tabs BEGIN SELECT RAISE(ABORT,'transient failure'); END;");
    close_view(&mut app, view);
    let tab = app.tab_manager.active_tab().unwrap();
    assert_eq!(tab.layout.leaf_count(), 2);
    assert_eq!(tab.buffer_for_view(view).unwrap().text(), "latest unsaved");
    store.exec_for_test("DROP TRIGGER refuse_view_archive");
    close_view(&mut app, view);
    assert_eq!(app.tab_manager.active_tab().unwrap().layout.leaf_count(), 1);
    drop(app);
    drop(store);
    let store = SessionStore::new(root.path().join("session"));
    let archive = store.closed_tabs().unwrap().remove(0);
    let restored = store.restore_closed_tab(&archive.token).unwrap();
    let buffer = restored.active_buffer();
    assert_eq!(buffer.temp_id, id);
    assert_eq!(buffer.text(), "latest unsaved");
    assert!(!buffer.document().history_entries().is_empty());
}

#[test]
fn failed_archive_commit_leaves_the_live_tab_open() {
    let root = tempfile::tempdir().unwrap();
    let mut app = test_app(root.path());
    app.tab_manager.set_tabs(tabs(), 0);
    let store = app.state.persistence.session_store.clone();
    session_manager::persist_session_now(&mut app).unwrap();
    let latest = || "latest unsaved text".to_owned();
    app.tab_manager.tabs.as_mut_slice()[0]
        .active_buffer_mut()
        .replace_text(latest());
    store.exec_for_test("CREATE TRIGGER refuse_archive BEFORE INSERT ON closed_tabs BEGIN SELECT RAISE(ABORT, 'transient failure'); END;");
    let count = app.tab_manager.tabs.len();
    close_tab(&mut app, 0);
    assert_eq!(app.tab_manager.tabs.len(), count);
    let tabs = app.tab_manager.tabs.as_slice();
    assert_eq!(tabs[0].active_buffer().text(), latest());
    store.exec_for_test("DROP TRIGGER refuse_archive");
    close_tab(&mut app, 0);
    assert_eq!(app.tab_manager.tabs.len(), count - 1);
    assert_eq!(store.newest_closed_text(), latest());
}

#[test]
fn retryable_session_save_failure_keeps_window_open_and_does_not_loop() {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path().join("session"));
    store.persist(&tabs(), 0, 16.0, false).unwrap();
    let mut app = app_on(store.clone(), root.path());
    app.set_session_persist_on_drop(false);
    store.exec_for_test("CREATE TRIGGER refuse BEFORE INSERT ON session_state BEGIN SELECT RAISE(ABORT, 'transient failure'); END;");
    crate::app::app_state::settings_controller::close_settings(&mut app);
    app.tab_manager.set_tabs(Vec::new(), 0);
    let ctx = egui::Context::default();
    let input = egui::RawInput::default();
    let _ = logic(&mut app, &ctx, &input);
    assert!(!app.state.window.close_in_progress);
    assert!(!store.writes_blocked());
    let count = app.state.status.history.len();
    for _ in 0..3 {
        let _ = logic(&mut app, &ctx, &input);
    }
    assert_eq!(app.state.status.history.len(), count);
    store.exec_for_test("DROP TRIGGER refuse");
    let _ = logic(&mut app, &ctx, &close_input());
    assert!(app.state.window.close_in_progress);
}

#[test]
fn closing_cold_split_retains_both_documents_and_remaining_layout() {
    let root = tempfile::tempdir().unwrap();
    let mut app = test_app(root.path());
    let (tab, view) = split_tab(
        note("first", "first unsaved"),
        note("second", "second unsaved"),
    );
    let cold = super::super::cold_tab_from_workspace_tab(&tab);
    let store = app.state.persistence.session_store.clone();
    store.persist(&[tab], 0, 14.0, false).unwrap();
    let shell = super::super::Restorer::cold_tab_shell(&cold);
    app.tab_manager.set_tabs(vec![shell], 0);
    app.tab_manager.set_cold_session_tab(0, cold);
    close_view(&mut app, view);
    assert_eq!(app.tab_manager.active_tab().unwrap().layout.leaf_count(), 1);
    session_manager::persist_session_now(&mut app).unwrap();
    let restored = store.load().unwrap().unwrap();
    assert_eq!(restored.tabs[0].active_buffer().text(), "first unsaved");
    assert_eq!(restored.tabs[0].layout.leaf_count(), 1);
    assert_eq!(store.newest_closed_text(), "second unsaved");
}

#[test]
fn unavailable_session_store_does_not_trap_tabs_or_split_panes() {
    use crate::app::services::file_service::FileService;
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("session"), "unavailable").unwrap();
    let mut app = test_app(root.path());
    assert!(app.state.persistence.session_restore_failed);
    let path = root.path().join("saved.txt");
    std::fs::write(&path, "saved").unwrap();
    let load = || {
        FileService::buffer_from_observed(&path, FileService::read_observed_file(&path).unwrap())
    };
    let (tab, view) = split_tab(load(), load());
    app.tab_manager
        .set_tabs(vec![tab, WorkspaceTab::untitled()], 0);
    close_view(&mut app, view);
    assert_eq!(app.tab_manager.active_tab().unwrap().layout.leaf_count(), 1);
    close_tab(&mut app, 0);
    let tabs = app.tab_manager.tabs.as_slice();
    assert_eq!(tabs.len(), 1);
    assert!(tabs[0].active_buffer().path.is_none());
    assert_eq!(
        std::fs::read_to_string(root.path().join("session")).unwrap(),
        "unavailable"
    );
}

#[test]
fn cold_documents_survive_a_failed_backup_and_retry_after_writer_retirement() {
    use super::super::{
        Restorer, SessionActiveSurface, SessionPersistRequest, cold_tab_from_workspace_tab,
    };
    let root = tempfile::tempdir().unwrap();
    let mut store = SessionStore::new(root.path().to_owned());
    let text = "retained λ🦀\r\n".repeat(50_000);
    let tab = WorkspaceTab::new(note("cold", &text));
    store
        .persist(std::slice::from_ref(&tab), 0, 16.0, false)
        .unwrap();
    let cold = cold_tab_from_workspace_tab(&tab);
    let shell = Restorer::cold_tab_shell(&cold);
    let cold_tabs = std::collections::HashMap::from([(0, cold)]);
    let capture = || {
        SessionPersistRequest::capture_with_cold_tabs(
            std::slice::from_ref(&shell),
            &cold_tabs,
            0,
            SessionActiveSurface::Workspace,
            16.0,
            false,
        )
    };
    let obstacle = root.path().join("session.db-journal");
    std::fs::create_dir(&obstacle).unwrap();
    assert!(store.start_new_session(capture()).is_err());
    std::fs::remove_dir(&obstacle).unwrap();
    let backup = store.start_new_session(capture()).unwrap();
    assert_eq!(
        store.load().unwrap().unwrap().tabs[0]
            .active_buffer()
            .text(),
        text
    );
    std::fs::remove_dir_all(backup).unwrap();
}

/// Check 7: the format break of the Markdown column. A real version-13
/// database (no `markdown` column) holding unsaved text takes the
/// incompatible-session path, and Start new session moves it to backup
/// byte for byte.
#[test]
fn a_version_13_session_with_unsaved_text_is_moved_to_backup_unmodified() {
    let root = tempfile::tempdir().unwrap();
    let mut unsaved = note("unsaved", "unsaved text");
    unsaved.is_dirty = true;
    let (session_root, previous) = session_changed_by(
        root.path(),
        &[WorkspaceTab::new(unsaved)],
        "ALTER TABLE documents DROP COLUMN markdown; PRAGMA user_version=13;",
    );
    let mut app = app_on(SessionStore::new(session_root.clone()), root.path());
    assert!(app.state.persistence.session_restore_failed);
    let status = app.state.status.current.as_ref().unwrap();
    assert!(status.detail.as_ref().unwrap().contains("version 13"));
    let tabs = app.tab_manager.tabs.as_slice();
    assert!(
        tabs.iter()
            .all(|tab| tab.buffers().all(|buffer| buffer.text() != "unsaved text"))
    );
    assert_eq!(
        std::fs::read(session_root.join("session.db")).unwrap(),
        previous
    );
    session_manager::start_new_session(&mut app, &egui::Context::default());
    wait_for_reset(&mut app);
    let (backup, _) = reset_backup(&app);
    assert_eq!(std::fs::read(backup.join("session.db")).unwrap(), previous);
    app.set_session_persist_on_drop(false);
    drop(app);
    std::fs::remove_dir_all(backup).unwrap();
}

#[test]
fn a_waiting_save_leaves_the_shown_document_to_the_user_and_stores_what_it_captured() {
    use crate::app::domain::{CharCursor, CursorRange};
    let root = tempfile::tempdir().unwrap();
    let mut app = test_app(root.path());
    app.tab_manager.set_tabs(tabs(), 0);
    let store = app.state.persistence.session_store.clone();
    let type_at_start = |app: &mut ScratchpadApp| {
        let tab = app.tab_manager.active_tab_mut().unwrap();
        let view = tab.layout.active_view_id;
        let (buffer, view) = tab.buffer_and_view_mut(view).unwrap();
        let caret = CursorRange::one(CharCursor::new(0));
        view.set_cursor_range_anchored(buffer, caret);
        buffer
            .replace_char_ranges_with_undo(&[(0..0, "x".into())], caret, caret)
            .unwrap();
        buffer.storage_revision()
    };
    let shared = |app: &ScratchpadApp| {
        let buffer = app.tab_manager.active_tab().unwrap().active_buffer();
        buffer.document().shares_piece_tree()
    };
    let captured = type_at_start(&mut app);
    let release = store.hold_writer_for_test();
    session_manager::request_session_persist(&mut app);
    let deadline = Instant::now() + std::time::Duration::from_secs(20);
    while shared(&app) && Instant::now() < deadline {
        std::thread::yield_now();
    }
    assert!(!shared(&app), "the save still waits, and the tree is free");
    let latest = type_at_start(&mut app);
    drop(release);
    wait_for_background_io(&mut app);
    let buffer = app.tab_manager.active_tab().unwrap().active_buffer();
    assert_eq!(buffer.storage_committed_revision, Some(captured.clone()));
    assert_ne!(captured, latest);
    assert_eq!(buffer.text(), "xxhealthy");
    let restored = store.load().unwrap().unwrap();
    assert_eq!(restored.tabs[0].active_buffer().text(), "xhealthy");
}
