use super::{
    AppSettings, FileOpenDisposition, ScratchpadApp, SessionStore, SettingsStore, StartupExecution,
    StartupOpenTarget, StartupOptions, StartupSessionBehavior,
};
use crate::app::{
    app_state::test_support::wait_for_background_io,
    domain::{BufferFreshness, BufferState, WorkspaceTab},
    services::file_controller::FileController,
};
use std::path::Path;

fn launch(
    root: &Path,
    execution: StartupExecution,
    saved: bool,
    settings: Option<AppSettings>,
    options: StartupOptions,
) -> ScratchpadApp {
    let sessions = SessionStore::new(root.join("session"));
    if saved {
        let tabs = ["first", "second"]
            .map(|name| WorkspaceTab::new(BufferState::new(name.into(), name.into(), None)));
        sessions.persist(&tabs, 1, 18.0, false).unwrap();
    }
    let store = SettingsStore::new(root.join("settings"));
    if let Some(settings) = settings {
        store.save(&settings).unwrap();
    }
    let mut app = ScratchpadApp::build_app(sessions, store, options, execution);
    app.set_session_persist_on_drop(false);
    wait_for_background_io(&mut app);
    assert!(!app.startup_restore_pending());
    app
}

#[test]
fn startup_modes_share_settings_precedence_restore_and_fallback_policy() {
    for execution in [StartupExecution::Blocking, StartupExecution::Background] {
        for saved in [false, true] {
            for settings_file in [false, true] {
                let root = tempfile::tempdir().unwrap();
                let mut settings = AppSettings::default();
                settings.editor.font_size = 23.0;
                let app = launch(
                    root.path(),
                    execution,
                    saved,
                    settings_file.then_some(settings),
                    StartupOptions::default(),
                );
                assert_eq!(app.tab_manager.tabs.len(), if saved { 2 } else { 1 });
                assert_eq!(app.tab_manager.active_tab_index, usize::from(saved));
                let buffer = app.tab_manager.active_tab().unwrap().active_buffer();
                assert_eq!(buffer.text(), if saved { "second" } else { "" });
                let expected = if settings_file {
                    23.0
                } else {
                    AppSettings::default().editor.font_size
                };
                assert_eq!(app.state.app_settings.editor.font_size, expected);
                assert!(!app.state.persistence.session_restore_failed);
            }
        }
    }
}

#[test]
fn startup_file_targets_and_explicit_restore_override_saved_preferences() {
    for execution in [StartupExecution::Blocking, StartupExecution::Background] {
        for (setting_restore, explicit, restored) in [
            (false, None, false),
            (false, Some(true), true),
            (true, Some(false), false),
        ] {
            for target in [
                None,
                Some(StartupOpenTarget::SeparateTabs),
                Some(StartupOpenTarget::TabIndex(0)),
            ] {
                let root = tempfile::tempdir().unwrap();
                let path = root.path().join("opened.txt");
                std::fs::write(&path, "opened").unwrap();
                let mut settings = AppSettings::default();
                settings.workspace.startup_session_behavior = if setting_restore {
                    StartupSessionBehavior::ContinuePreviousSession
                } else {
                    StartupSessionBehavior::StartFreshSession
                };
                settings.workspace.file_open_disposition = FileOpenDisposition::CurrentTab;
                let options = StartupOptions {
                    restore_session: explicit.unwrap_or(true),
                    restore_session_explicit: explicit.is_some(),
                    open_target: target.unwrap_or(StartupOpenTarget::SeparateTabs),
                    open_target_explicit: target.is_some(),
                    files: vec![path.clone()],
                    startup_notice: None,
                };
                let app = launch(root.path(), execution, true, Some(settings), options);
                let separate = target == Some(StartupOpenTarget::SeparateTabs);
                assert_eq!(
                    app.tab_manager.tabs.len(),
                    1 + usize::from(restored) + usize::from(separate)
                );
                let (index, _) = app.tab_manager.find_tab_by_path(&path).unwrap();
                assert_eq!(
                    index,
                    if separate {
                        1 + usize::from(restored)
                    } else if target == Some(StartupOpenTarget::TabIndex(0)) {
                        0
                    } else {
                        usize::from(restored)
                    }
                );
                let texts: Vec<_> = app
                    .tab_manager
                    .tabs
                    .as_slice()
                    .iter()
                    .flat_map(WorkspaceTab::buffers)
                    .map(BufferState::text)
                    .collect();
                assert!(texts.iter().any(|text| text == "opened"));
                assert_eq!(texts.iter().any(|text| text == "first"), restored);
                assert_eq!(
                    texts.iter().filter(|text| text.is_empty()).count(),
                    usize::from(!restored),
                    "the initial untitled buffer is retained, not duplicated"
                );
            }
        }
    }
}

/// Launches with `path` on the command line, going on with the last session.
fn launch_with(root: &Path, path: &Path, target: StartupOpenTarget) -> ScratchpadApp {
    let options = StartupOptions {
        files: vec![path.to_owned()],
        open_target: target,
        open_target_explicit: true,
        ..StartupOptions::default()
    };
    launch(root, StartupExecution::Background, false, None, options)
}

#[test]
fn a_name_without_a_file_opens_empty_and_the_first_save_makes_the_file() {
    for target in [
        StartupOpenTarget::SeparateTabs,
        StartupOpenTarget::ActiveTab,
    ] {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("new.md");
        let mut app = launch_with(root.path(), &path, target);
        assert!(!path.exists(), "nothing is written before a save");

        let (index, _) = app.tab_manager.find_tab_by_path(&path).unwrap();
        let buffer = app.tab_manager.tabs[index].active_buffer();
        assert_eq!(
            (buffer.name.as_str(), buffer.text().as_str()),
            ("new.md", "")
        );
        assert!(!buffer.is_dirty);

        assert!(!FileController::save_file_at(&mut app, index) || !path.exists());
        wait_for_background_io(&mut app);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "");
        let buffer = app.tab_manager.tabs[index].active_buffer();
        assert!(!buffer.awaits_first_save());
    }
}

#[test]
fn a_name_that_cannot_be_a_new_file_is_a_failed_open() {
    let root = tempfile::tempdir().unwrap();
    for name in ["no folder/new.md", "new.md/"] {
        let app = launch_with(
            root.path(),
            &root.path().join(name),
            StartupOpenTarget::SeparateTabs,
        );
        let mut buffers = app.tab_manager.tabs.iter().flat_map(WorkspaceTab::buffers);
        assert!(buffers.all(|buffer| buffer.path.is_none()), "{name}");
    }
}

#[test]
fn a_file_without_its_first_save_keeps_its_path_and_text_over_a_restart() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("new.md");
    let mut app = launch_with(root.path(), &path, StartupOpenTarget::SeparateTabs);
    let (index, _) = app.tab_manager.find_tab_by_path(&path).unwrap();
    let buffer = app.tab_manager.tabs[index].active_buffer_mut();
    buffer.replace_text("draft".to_owned());
    buffer.mark_dirty_after_local_edit();
    let sessions = &app.state.persistence.session_store;
    sessions
        .persist(&app.tab_manager.tabs, index, 18.0, false)
        .unwrap();
    drop(app);

    let options = StartupOptions::default();
    let mut app = launch(
        root.path(),
        StartupExecution::Blocking,
        false,
        None,
        options,
    );
    let (index, _) = app.tab_manager.find_tab_by_path(&path).unwrap();
    let buffer = app.tab_manager.tabs[index].active_buffer();
    assert_eq!(
        (buffer.name.as_str(), buffer.text().as_str()),
        ("new.md", "draft")
    );
    FileController::save_file_at(&mut app, index);
    wait_for_background_io(&mut app);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "draft");
}

#[test]
fn a_file_that_appears_before_the_first_save_is_not_overwritten() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("new.md");
    let mut app = launch_with(root.path(), &path, StartupOpenTarget::SeparateTabs);
    let (index, _) = app.tab_manager.find_tab_by_path(&path).unwrap();
    let buffer = app.tab_manager.tabs[index].active_buffer_mut();
    buffer.replace_text("mine".to_owned());
    buffer.mark_dirty_after_local_edit();
    std::fs::write(&path, "theirs").unwrap();
    FileController::save_file_at(&mut app, index);
    wait_for_background_io(&mut app);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "theirs");
    let buffer = app.tab_manager.tabs[index].active_buffer();
    assert_eq!(buffer.text(), "mine");
    assert_eq!(buffer.freshness, BufferFreshness::ConflictOnDisk);

    // The conflict is still one after a restart.
    let sessions = &app.state.persistence.session_store;
    sessions
        .persist(&app.tab_manager.tabs, index, 18.0, false)
        .unwrap();
    drop(app);
    let options = StartupOptions::default();
    let mut app = launch(
        root.path(),
        StartupExecution::Blocking,
        false,
        None,
        options,
    );
    let (index, _) = app.tab_manager.find_tab_by_path(&path).unwrap();
    FileController::save_file_at(&mut app, index);
    wait_for_background_io(&mut app);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "theirs");
}

#[test]
fn startup_failure_keeps_the_save_fence_with_or_without_requested_files() {
    for execution in [StartupExecution::Blocking, StartupExecution::Background] {
        for with_file in [false, true] {
            let root = tempfile::tempdir().unwrap();
            std::fs::write(root.path().join("session"), "preserve broken store").unwrap();
            let path = root.path().join("opened.txt");
            std::fs::write(&path, "opened").unwrap();
            let options = StartupOptions {
                files: if with_file {
                    vec![path.clone()]
                } else {
                    vec![]
                },
                ..StartupOptions::default()
            };
            let mut app = launch(root.path(), execution, false, None, options);
            assert!(app.state.persistence.session_restore_failed);
            assert_eq!(app.tab_manager.tabs.len(), 1 + usize::from(with_file));
            assert_eq!(app.tab_manager.find_tab_by_path(&path).is_some(), with_file);
            crate::app::services::session_manager::persist_session_now(&mut app).unwrap();
            assert_eq!(
                std::fs::read_to_string(root.path().join("session")).unwrap(),
                "preserve broken store"
            );
        }
    }
}
