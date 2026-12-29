use super::{
    BufferState, Duration, Instant, ScratchpadApp, SessionStore, SettingsStore, StartupOptions,
    WorkspaceTab, egui, hidden_input, logic, test_app,
};
use crate::app::app_state::{PendingBackgroundAction, PendingStartupRestoreAction, frame};
use crate::app::services::{background_io::BackgroundIoResult, session_manager};

pub(super) fn deliver(app: &mut ScratchpadApp, result: BackgroundIoResult) {
    let (tx, rx) = std::sync::mpsc::channel();
    app.state.background_io.rx = rx;
    tx.send(result).unwrap();
    app.drain_background_io_results();
}

fn saved_tabs() -> Vec<WorkspaceTab> {
    ["a.txt", "b.txt"]
        .into_iter()
        .map(|name| WorkspaceTab::new(BufferState::new(name.into(), format!("saved {name}"), None)))
        .collect()
}

fn assert_original_session(store: &SessionStore) {
    let restored = store.load().unwrap().unwrap();
    assert_eq!(restored.tabs.len(), 2);
    for (tab, name) in restored.tabs.iter().zip(["a.txt", "b.txt"]) {
        assert_eq!(tab.active_buffer().name, name);
        assert_eq!(tab.active_buffer().text(), format!("saved {name}"));
    }
}

#[test]
fn closing_or_dropping_before_first_frame_preserves_the_saved_session() {
    for explicit_close in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let store = SessionStore::new(root.path().join("session"));
        store.persist(&saved_tabs(), 1, 16.0, false).unwrap();
        let mut app = ScratchpadApp::with_stores_and_runtime_startup(
            store.clone(),
            SettingsStore::new(root.path().join("settings")),
            StartupOptions::default(),
        );
        assert!(app.startup_restore_pending());
        if explicit_close {
            let ctx = egui::Context::default();
            let mut input = hidden_input();
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .events
                .push(egui::ViewportEvent::Close);
            let output = logic(&mut app, &ctx, &input);
            assert!(
                output.viewport_commands[&egui::ViewportId::ROOT]
                    .contains(&egui::ViewportCommand::Close)
            );
            assert!(app.state.window.close_in_progress);
        }
        drop(app);
        assert_original_session(&store);
    }
}

// Hold the restore deterministically, independently of the worker's speed. Results
// can be delivered explicitly to exercise the streamed-prefix and failure windows.
pub(super) fn hold_restore(app: &mut ScratchpadApp) -> u64 {
    let id = app.state.background_io.allocate_background_request_id();
    app.state.background_io.insert_pending_background_action(
        id,
        PendingBackgroundAction::StartupRestore(PendingStartupRestoreAction::new(
            StartupOptions::default(),
        )),
    );
    id
}

#[test]
fn placeholder_close_and_streamed_prefix_cannot_save_or_trigger_empty_exit() {
    let root = tempfile::tempdir().unwrap();
    let mut app = test_app(root.path());
    let store = app.state.persistence.session_store.clone();
    store.persist(&saved_tabs(), 1, 16.0, false).unwrap();
    let request_id = hold_restore(&mut app);
    super::super::settings_controller::close_settings(&mut app);
    super::super::workspace_controller::perform_close_tab(&mut app, 0);
    let ctx = egui::Context::default();
    let _ = logic(&mut app, &ctx, &hidden_input());
    assert!(!app.state.window.close_in_progress);
    assert!(!app.state.window.empty_workspace_exit_attempted);
    assert_original_session(&store);

    deliver(
        &mut app,
        BackgroundIoResult::SessionTabRestored {
            request_id,
            tab_index: 0,
            tab: Box::new(saved_tabs().remove(0)),
            cold_session_tab: None,
        },
    );
    assert_eq!(app.tab_manager.tabs.len(), 1);
    app.tab_manager.mark_session_dirty();
    app.state.persistence.last_session_persist =
        Instant::now().checked_sub(Duration::from_secs(2)).unwrap();
    session_manager::maybe_persist_session(&mut app, &ctx);
    assert!(!app.state.background_io.has_pending_persist());
    session_manager::persist_session_now(&mut app).unwrap();
    assert!(app.tab_manager.session_dirty);
    assert_original_session(&store);

    app.set_session_persist_on_drop(true);
    drop(app);
    assert_original_session(&store);
}

#[test]
fn failed_streamed_restore_keeps_the_persistence_fence_after_pending_action_is_removed() {
    let root = tempfile::tempdir().unwrap();
    let mut app = test_app(root.path());
    let store = app.state.persistence.session_store.clone();
    store.persist(&saved_tabs(), 1, 16.0, false).unwrap();
    let request_id = hold_restore(&mut app);
    deliver(
        &mut app,
        BackgroundIoResult::SessionRestored {
            request_id,
            result: Err("injected restore failure".into()),
        },
    );
    assert!(!app.startup_restore_pending());
    assert!(app.state.persistence.session_restore_failed);
    session_manager::persist_session_now(&mut app).unwrap();
    app.set_session_persist_on_drop(true);
    drop(app);
    assert_original_session(&store);
}

#[test]
fn permanently_unavailable_store_does_not_trap_window_or_retry_on_drop() {
    let root = tempfile::tempdir().unwrap();
    let session_root = root.path().join("not-a-directory");
    std::fs::write(&session_root, b"preserve me").unwrap();
    let mut app = ScratchpadApp::with_stores_and_startup(
        SessionStore::new(session_root.clone()),
        SettingsStore::new(root.path().join("settings")),
        StartupOptions {
            restore_session: false,
            restore_session_explicit: true,
            ..Default::default()
        },
    );
    super::super::settings_controller::close_settings(&mut app);
    super::super::workspace_controller::perform_close_tab(&mut app, 0);
    crate::app::app_state::test_support::wait_for_background_io(&mut app);
    let ctx = egui::Context::default();
    let output = logic(&mut app, &ctx, &hidden_input());
    assert!(
        output.viewport_commands[&egui::ViewportId::ROOT].contains(&egui::ViewportCommand::Close)
    );
    assert!(app.state.window.close_in_progress);
    assert!(!app.state.persistence.persist_session_on_drop);
    let statuses = app.state.status.history.len();
    let _ = logic(&mut app, &ctx, &hidden_input());
    assert_eq!(app.state.status.history.len(), statuses);
    drop(app);
    assert_eq!(std::fs::read(session_root).unwrap(), b"preserve me");
}

#[test]
fn automatic_exit_failure_is_attempted_once_and_explicit_close_can_retry() {
    let root = tempfile::tempdir().unwrap();
    let mut app = test_app(root.path());
    super::super::settings_controller::close_settings(&mut app);
    super::super::workspace_controller::perform_close_tab(&mut app, 0);
    crate::app::app_state::test_support::wait_for_background_io(&mut app);
    let settings_root = root.path().join("blocked-settings");
    std::fs::write(&settings_root, b"block directory creation").unwrap();
    app.state.persistence.settings_store = SettingsStore::new(settings_root.clone());
    let ctx = egui::Context::default();
    let _ = logic(&mut app, &ctx, &hidden_input());
    assert!(!app.state.window.close_in_progress);
    assert!(app.state.window.empty_workspace_exit_attempted);
    let statuses = app.state.status.history.len();
    for _ in 0..3 {
        let _ = logic(&mut app, &ctx, &hidden_input());
    }
    assert_eq!(app.state.status.history.len(), statuses);
    std::fs::remove_file(settings_root).unwrap();
    frame::request_exit(&mut app, &ctx);
    assert!(app.state.window.close_in_progress);
}

#[test]
fn text_typed_before_the_session_is_restored_stays_in_its_own_tab() {
    let root = tempfile::tempdir().unwrap();
    let mut app = test_app(root.path());
    let request_id = hold_restore(&mut app);
    // The saved tabs can have the ids that the empty tab was given.
    let taken = app.tab_manager.tabs[0].active_buffer().id;
    let taken_view = app.tab_manager.tabs[0].layout.active_view_id();
    let mut harness = crate::app::app_state::test_support::app_ui_harness(app);
    harness.event(egui::Event::Text("typed".into()));
    harness.run_steps(1);

    for (tab_index, mut tab) in saved_tabs().into_iter().enumerate() {
        if tab_index == 0 {
            tab.buffers_mut().next().unwrap().id = taken;
            let view = &mut tab.layout.views_mut()[0];
            (view.id, view.buffer_id) = (taken_view, taken);
            tab.layout.root_pane = crate::app::domain::PaneNode::leaf(taken_view);
            tab.layout.active_view_id = taken_view;
        }
        let tab = BackgroundIoResult::SessionTabRestored {
            request_id,
            tab_index,
            tab: Box::new(tab),
            cold_session_tab: None,
        };
        deliver(harness.state_mut(), tab);
        harness.run_steps(2);
        harness.event(egui::Event::Text("+".into()));
        harness.run_steps(1);
    }
    let restored = crate::app::services::session_store::RestoredSession {
        tabs: Vec::new(),
        active_tab_index: 1,
        active_surface: crate::app::services::session_store::SessionActiveSurface::Workspace,
        restore_status: None,
    };
    let end = BackgroundIoResult::SessionRestored {
        request_id,
        result: Ok(Some(restored)),
    };
    deliver(harness.state_mut(), end);
    harness.run_steps(2);

    let tabs = &harness.state().tab_manager;
    let texts: Vec<_> = tabs
        .tabs
        .iter()
        .map(|tab| tab.active_buffer().text())
        .collect();
    assert_eq!(texts, ["saved a.txt", "saved b.txt", "typed++"]);
    assert_eq!(tabs.active_tab_index, 2);
}

#[test]
fn a_saved_tab_that_cannot_be_read_does_not_stop_the_others_from_loading() {
    let root = tempfile::tempdir().unwrap();
    let mut tabs = saved_tabs();
    tabs.extend(saved_tabs());
    let mut app = crate::app::app_state::test_support::partly_loaded_app(root.path(), tabs, 1);
    // The app hears that each tab is damaged in place of what the worker found.
    let (answers, rx) = std::sync::mpsc::channel();
    let worker = std::mem::replace(&mut app.state.background_io.rx, rx);
    let mut loading = Vec::new();
    loop {
        app.queue_next_progressive_session_hydration();
        let actions = &app.state.background_io.pending_background_actions;
        let hydration = actions.iter().find_map(|(id, action)| match action {
            PendingBackgroundAction::HydrateSessionTab(tab) => {
                Some((*id, tab.expected_buffer_ids.clone()))
            }
            _ => None,
        });
        let Some((request_id, documents)) = hydration else {
            break;
        };
        assert!(!loading.contains(&documents), "asked for again");
        loading.push(documents);
        // Its queue is short: a request that does not fit is carried out at once.
        worker.recv_timeout(Duration::from_secs(20)).unwrap();
        let failed = BackgroundIoResult::SessionTabHydrated {
            request_id,
            tab_index: 0,
            result: Err("damaged".into()),
        };
        answers.send(failed).unwrap();
        app.drain_background_io_results();
    }
    assert_eq!(loading.len(), 3);
}
