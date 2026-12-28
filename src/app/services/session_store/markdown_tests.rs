//! Check 7: the per-tab Markdown flag through the session and every path
//! that rebuilds a document.
use super::{
    CapturedClosedTab, Restorer, SessionPersistRequest, SessionStore, cold_tab_from_workspace_tab,
};
use crate::app::app_state::test_support;
use crate::app::commands::{AppCommand, WorkspaceCommand, handle_command};
use crate::app::domain::markdown::SavedTables;
use crate::app::domain::{BufferState, PieceSource, WorkspaceTab};
use crate::app::services::file_service::FileService;
use crate::app::services::session_manager;

fn with_markdown(mut buffer: BufferState) -> BufferState {
    buffer.markdown = true;
    buffer
}

/// Switching Markdown on starts a fence scan, whose work the Markdown-off
/// zero-work assertions of other tests must not see.
fn metrics_guard() -> crate::app::capacity_metrics::MetricsTestGuard {
    crate::app::capacity_metrics::markdown_work_guard()
}

#[test]
fn markdown_is_off_by_default_for_every_file_including_markdown_files() {
    let root = tempfile::tempdir().unwrap();
    let path = test_support::write_file(root.path(), "notes.md", "# Title\n");
    assert!(!BufferState::new("notes.md".into(), "# Title".into(), Some(path.clone())).markdown);
    let opened = FileService::build_buffer_from_file_content(
        &path,
        FileService::read_file(&path).unwrap(),
        Some(FileService::read_disk_state(&path).unwrap()),
    );
    assert!(!opened.markdown);
}

#[test]
fn the_flag_survives_save_and_restore_without_the_control_character_guard() {
    let directory = tempfile::tempdir().unwrap();
    let store = SessionStore::new(directory.path().to_owned());
    // No control characters: the restore guard clears `show_control_chars`,
    // and must leave Markdown alone.
    let mut on = with_markdown(BufferState::new("on.md".into(), "# plain".into(), None));
    on.show_control_chars = true;
    let off = BufferState::new("off.md".into(), "# plain".into(), None);
    let (on_id, off_id) = (on.id, off.id);
    store
        .persist(
            &[WorkspaceTab::new(on), WorkspaceTab::new(off)],
            0,
            14.0,
            false,
        )
        .unwrap();
    let restored = store.load().unwrap().unwrap();
    let find = |id| {
        restored
            .tabs
            .iter()
            .find_map(|tab| tab.buffer_by_id(id))
            .unwrap()
    };
    assert!(find(on_id).markdown);
    assert!(!find(on_id).show_control_chars, "the guard still applies");
    assert!(!find(off_id).markdown);
}

#[test]
fn cold_tab_shells_carry_the_flag() {
    let tab = WorkspaceTab::new(with_markdown(BufferState::new(
        "cold.md".into(),
        "# cold".into(),
        None,
    )));
    let cold = cold_tab_from_workspace_tab(&tab);
    assert!(Restorer::cold_tab_shell(&cold).active_buffer().markdown);
}

#[test]
fn reopening_a_closed_tab_keeps_the_flag_even_when_the_file_changed() {
    let root = tempfile::tempdir().unwrap();
    let path = test_support::write_file(root.path(), "file.md", "# original");
    let buffer = with_markdown(test_support::disk_buffer(&path, "# original"));
    let closed = CapturedClosedTab::capture(&WorkspaceTab::new(buffer), None);
    let token = closed.token.clone();
    let store = SessionStore::new(root.path().join("session"));
    let mut request = SessionPersistRequest::capture(&[], 0, 14.0, false);
    request.closed_tabs.push(closed);
    store.persist_request(request).unwrap();
    std::fs::write(&path, "# changed on disk").unwrap();
    let reopened = store.reopen_archive(&token).unwrap();
    let buffer = reopened.active_buffer();
    assert_eq!(buffer.text(), "# changed on disk");
    assert!(buffer.markdown);
}

#[test]
fn reload_and_preview_hydration_keep_the_flag() {
    for (loading_preview, prepared) in [(false, false), (true, false), (false, true)] {
        let mut buffer = with_markdown(BufferState::new("a.md".into(), "# old".into(), None));
        buffer.is_loading_preview = loading_preview;
        let mut loaded = BufferState::new("a.md".into(), "# new\n".into(), None);
        if prepared {
            loaded = buffer.clone();
            loaded.markdown = false;
            loaded.prepared_history_base = Some(buffer.document().history_token());
        }
        assert!(buffer.replace_from_loaded_buffer_source(loaded, PieceSource::External));
        assert!(buffer.markdown, "{loading_preview} {prepared}");
    }
}

/// Text edited since a load of it was prepared stays, and how its tables are
/// shown with it.
#[test]
fn a_refused_load_leaves_the_tables_as_they_are_shown() {
    let mut buffer = with_markdown(BufferState::new("a.md".into(), "# old".into(), None));
    buffer.tables = Some(SavedTables::wrapping(3, true));
    let mut loaded = buffer.clone();
    loaded.tables = None;
    let other = BufferState::new("b.md".into(), "# other".into(), None);
    loaded.prepared_history_base = Some(other.document().history_token());
    assert!(!buffer.replace_from_loaded_buffer_source(loaded, PieceSource::External));
    assert_eq!(buffer.tables, Some(SavedTables::wrapping(3, true)));
}

#[test]
fn toggling_a_cold_tab_hydrates_it_and_persists_without_dirtying_the_file() {
    let _metrics = metrics_guard();
    let root = tempfile::tempdir().unwrap();
    let path = test_support::write_file(root.path(), "clean.md", "# clean\n");
    let mut app = test_support::test_app(root.path());
    let tab = WorkspaceTab::new(test_support::disk_buffer(&path, "# clean\n"));
    let buffer_id = tab.active_buffer().id;
    let store = app.state.persistence.session_store.clone();
    store
        .persist(std::slice::from_ref(&tab), 0, 14.0, false)
        .unwrap();
    let cold = cold_tab_from_workspace_tab(&tab);
    app.tab_manager
        .set_tabs(vec![Restorer::cold_tab_shell(&cold)], 0);
    app.tab_manager.set_cold_session_tab(0, cold);
    app.tab_manager.session_dirty = false;
    // The fence scan switching Markdown on starts waits on the held
    // analysis lane: none of it runs, so no Markdown work outlives the test.
    let _lane = app.state.background_io.tx.hold_analysis_lane_for_test();

    // What the tab menu does: activate (which hydrates), then toggle.
    handle_command(
        &mut app,
        AppCommand::Workspace(WorkspaceCommand::ActivateTab { index: 0 }),
    );
    app.toggle_tab_markdown(0);
    assert!(app.tab_manager.cold_session_tabs().is_empty());
    let buffer = app.tab_manager.active_tab().unwrap().active_buffer();
    assert_eq!(buffer.id, buffer_id);
    assert!(buffer.markdown && !buffer.is_dirty);
    assert!(app.tab_manager.session_dirty, "a session change");
    assert!(app.markdown_fence_index(buffer_id).is_some());

    session_manager::persist_session_now(&mut app).unwrap();
    let restored = store.load().unwrap().unwrap();
    let buffer = restored.tabs[0].active_buffer();
    assert!(buffer.markdown && !buffer.is_dirty);

    app.toggle_tab_markdown(0);
    assert!(app.markdown_fence_index(buffer_id).is_none());
    let buffer = app.tab_manager.active_tab().unwrap().active_buffer();
    assert!(!buffer.markdown && !buffer.document().has_fence_edit_log());
}
