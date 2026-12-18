use super::{
    error,
    test_fixture::{count, database, reopen, request, scalar, tab},
};
use crate::app::{
    app_state::{
        ScratchpadApp,
        test_support::{close_tab, close_view, note, split_tab, test_app, write_file},
        workspace_controller,
    },
    services::{
        file_controller::FileController,
        session_manager,
        session_store::{
            activity::{ActivityEvent, ActivityKind},
            timeline::TimelineKind,
        },
    },
};
use futures_lite::future::block_on;
use std::assert_matches;

#[test]
fn activity_alone_commits_and_repeated_captures_are_idempotent() {
    block_on(async {
        let (root, mut db) = database().await;
        let tabs = vec![tab("")];
        db.persist(request(&tabs), 1).await.unwrap();
        let recency = db
            .integer("SELECT edit_seq FROM document_history")
            .await
            .unwrap();
        let event = ActivityEvent::new(ActivityKind::Opened, tabs[0].active_buffer());
        for generation in [2, 3] {
            let mut save = request(&tabs);
            save.activity.push(event.clone());
            let profile = db.persist(save, generation).await.unwrap();
            assert!(profile.manifest_write_ns > 0);
            assert_eq!(profile.snapshot_bytes_read, 0);
            assert_eq!(profile.snapshot_bytes_hashed, 0);
            assert_eq!(count(&db, "activity").await, 1);
            assert_eq!(
                scalar(&db, "SELECT edit_seq FROM document_history").await,
                recency
            );
        }
        let sequence = event.sequence;
        let db = reopen(db, &root).await;
        assert!(crate::app::domain::buffer::next_text_history_global_seq() > sequence);
        assert_eq!(
            db.timeline_page(None, vec![], String::new())
                .await
                .unwrap()
                .rows
                .len(),
            1
        );
    });
}

#[test]
fn activity_and_document_changes_roll_back_together_when_a_reference_is_missing() {
    block_on(async {
        let (_root, mut db) = database().await;
        let mut tabs = vec![tab("before")];
        db.persist(request(&tabs), 1).await.unwrap();
        tabs[0].active_buffer_mut().replace_text("after".into());
        let mut event = ActivityEvent::new(ActivityKind::Opened, tabs[0].active_buffer());
        event.document = "missing".into();
        let mut save = request(&tabs);
        save.activity.push(event);
        assert!(db.persist(save, 2).await.is_err());
        assert_eq!(count(&db, "activity").await, 0);
        assert_eq!(
            db.read_all_contents().await.unwrap()[&tabs[0].active_buffer().temp_id],
            "before"
        );
    });
}

/// An app in `root` with `root/file.txt` holding `text` open in the active
/// tab; the file's path.
fn opened(root: &tempfile::TempDir, text: &str) -> (ScratchpadApp, std::path::PathBuf) {
    let path = write_file(root.path(), "file.txt", text);
    let mut app = test_app(root.path());
    FileController::open_paths(&mut app, vec![path.clone()]);
    (app, path)
}

fn active_id(app: &ScratchpadApp) -> String {
    let tab = app.tab_manager.active_tab().unwrap();
    tab.active_buffer().temp_id.clone()
}

fn close_active_tab(app: &mut ScratchpadApp) {
    close_tab(app, app.tab_manager.active_tab_index);
}

#[test]
fn open_edit_close_reopen_and_restart_keep_one_ordered_feed() {
    let root = tempfile::tempdir().unwrap();
    let (mut app, path) = opened(&root, "one");
    let document = active_id(&app);
    let tab = app.tab_manager.active_tab_mut().unwrap();
    let buffer = tab.active_buffer_mut();
    buffer.document_mut().replace_exact_with_history("local");
    buffer.mark_dirty_after_local_edit();
    close_active_tab(&mut app);
    let store = app.state.persistence.session_store.clone();
    let rows = store.timeline_rows_for_test();
    assert_eq!(rows.len(), 3);
    assert_matches!(rows[0].kind, TimelineKind::Activity(ActivityKind::Closed));
    assert!(rows[1].node().is_some());
    assert_matches!(rows[2].kind, TimelineKind::Activity(ActivityKind::Opened));
    FileController::open_paths(&mut app, vec![path.clone()]);
    session_manager::persist_session_now(&mut app).unwrap();
    assert_eq!(active_id(&app), document);
    let before = store.timeline_rows_for_test().len();
    assert_eq!(before, 4);
    app.set_session_persist_on_drop(true);
    drop(app);
    drop(store);
    let app = test_app(root.path());
    assert!(app.state.persistence.pending_activity.is_empty());
    let store = &app.state.persistence.session_store;
    assert_eq!(store.timeline_rows_for_test().len(), before);
    assert_eq!(std::fs::read_to_string(path).unwrap(), "one");
}

#[test]
fn an_empty_disk_file_has_open_and_close_rows_but_a_blank_untitled_document_leaves_none() {
    let root = tempfile::tempdir().unwrap();
    let (mut app, _) = opened(&root, "");
    close_active_tab(&mut app);
    let rows = app.state.persistence.session_store.timeline_rows_for_test();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|r| r.node().is_none()));
    workspace_controller::new_tab(&mut app);
    let document = active_id(&app);
    let pending = |app: &ScratchpadApp, kind: Option<ActivityKind>| {
        let events = &app.state.persistence.pending_activity;
        events
            .iter()
            .any(|e| e.document == document && kind.is_none_or(|kind| e.kind == kind))
    };
    assert!(pending(&app, Some(ActivityKind::Created)));
    close_active_tab(&mut app);
    assert!(!pending(&app, None));
    let documents = app
        .state
        .persistence
        .session_store
        .worker()
        .unwrap()
        .call(move |db| {
            block_on(
                db.query_collect("SELECT id FROM documents WHERE id=?", [document], |r| {
                    r.get::<String>(0).map_err(error)
                }),
            )
        })
        .unwrap();
    assert!(documents.is_empty());
}

#[test]
fn failed_close_activity_commit_keeps_the_document_open_and_pending_work_retryable() {
    let root = tempfile::tempdir().unwrap();
    let (mut app, _) = opened(&root, "one");
    let store = app.state.persistence.session_store.clone();
    store.exec_for_test("CREATE TRIGGER refuse_closed BEFORE INSERT ON activity WHEN new.kind='closed' BEGIN SELECT RAISE(ABORT,'injected close failure'); END;");
    let count = app.tab_manager.tabs.len();
    close_active_tab(&mut app);
    assert_eq!(app.tab_manager.tabs.len(), count);
    assert_eq!(app.state.persistence.pending_activity.len(), 1);
    store.exec_for_test("DROP TRIGGER refuse_closed");
    close_active_tab(&mut app);
    assert_eq!(app.tab_manager.tabs.len(), count - 1);
    assert!(app.state.persistence.pending_activity.is_empty());
    assert_eq!(store.timeline_rows_for_test().len(), 2);
}

#[test]
fn closing_a_second_view_does_not_close_the_document() {
    let root = tempfile::tempdir().unwrap();
    let (mut app, _) = opened(&root, "one");
    let tab = app.tab_manager.active_tab_mut().unwrap();
    let view = tab
        .split_active_view(crate::app::domain::SplitAxis::Vertical)
        .unwrap();
    session_manager::persist_session_now(&mut app).unwrap();
    close_view(&mut app, view);
    assert_eq!(app.tab_manager.active_tab().unwrap().layout.leaf_count(), 1);
    let rows = app.state.persistence.session_store.timeline_rows_for_test();
    assert_eq!(rows.len(), 1);
    assert_matches!(rows[0].kind, TimelineKind::Activity(ActivityKind::Opened));
}

#[test]
fn closing_a_cold_blank_untitled_document_removes_its_creation_without_hydrating() {
    let root = tempfile::tempdir().unwrap();
    let mut app = test_app(root.path());
    workspace_controller::new_tab(&mut app);
    session_manager::persist_session_now(&mut app).unwrap();
    let index = app.tab_manager.active_tab_index;
    let cold = crate::app::services::session_store::cold_tab_from_workspace_tab(
        &app.tab_manager.tabs.as_slice()[index],
    );
    app.tab_manager.set_cold_session_tab(index, cold);
    close_tab(&mut app, index);
    let store = &app.state.persistence.session_store;
    assert!(store.timeline_rows_for_test().is_empty());
    assert!(!app.state.background_io.has_pending_session_hydration());
}

#[test]
fn promoting_an_open_split_pane_does_not_record_another_open() {
    use crate::app::commands::{AppCommand, WorkspaceCommand, handle_command};
    let root = tempfile::tempdir().unwrap();
    let mut app = test_app(root.path());
    let (tab, view) = split_tab(note("first", "first"), note("second", "second"));
    workspace_controller::append_tab(&mut app, tab);
    session_manager::persist_session_now(&mut app).unwrap();
    let store = app.state.persistence.session_store.clone();
    let before = store.timeline_rows_for_test().len();
    let tabs = app.tab_manager.tabs.len();
    handle_command(
        &mut app,
        AppCommand::Workspace(WorkspaceCommand::PromoteViewToTab { view_id: view }),
    );
    assert_eq!(app.tab_manager.tabs.len(), tabs + 1);
    assert!(app.state.persistence.pending_activity.is_empty());
    assert_eq!(store.timeline_rows_for_test().len(), before);
}

#[test]
fn replace_operation_and_group_members_survive_database_reopen() {
    block_on(async {
        let (root, mut db) = database().await;
        let mut tabs = vec![tab("foo"), tab("foo foo")];
        db.persist(request(&tabs), 1).await.unwrap();
        for workspace in &mut tabs {
            let buffer = workspace.active_buffer_mut();
            let count = buffer.document().piece_tree().len_chars();
            buffer
                .replace_char_ranges_with_undo(
                    &[(0..count, "bar".into())],
                    crate::app::domain::CursorRange::default(),
                    crate::app::domain::CursorRange::default(),
                )
                .unwrap();
        }
        let operation = crate::app::domain::buffer::next_text_history_global_seq();
        for workspace in &mut tabs {
            workspace
                .active_buffer_mut()
                .document_mut()
                .stamp_search_operation(operation);
        }
        let event = ActivityEvent::new(
            ActivityKind::ReplaceAll {
                operation_id: operation,
                files: 2,
                matches: 3,
            },
            tabs[0].active_buffer(),
        );
        let mut save = request(&tabs);
        save.activity.push(event.clone());
        db.persist(save, 2).await.unwrap();
        let db = reopen(db, &root).await;
        let rows = db
            .timeline_page(None, vec![], String::new())
            .await
            .unwrap()
            .rows;
        assert!(rows.iter().any(|row| matches!(row.kind, TimelineKind::Activity(ActivityKind::ReplaceAll { operation_id, files: 2, matches: 3 }) if operation_id == operation)));
        assert_eq!(
            rows.iter()
                .filter(|row| row.node().is_some() && row.cursor.sequence == operation)
                .count(),
            2
        );
        assert_eq!(rows[0].summary, "Replace all · 3 matches in 2 files");
        assert_eq!(count(&db, "replace_operations").await, 1);
    });
}
