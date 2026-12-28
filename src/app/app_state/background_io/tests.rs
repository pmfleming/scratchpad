use super::{
    LoadedPathResult, PendingBackgroundAction, PendingEncodingComplianceAction,
    PendingSessionHydrationAction, PendingTextMetadataAction, ScratchpadApp,
    cold_session_tab_buffer_ids,
};
use crate::app::app_state::PendingOpenTabsAction;
use crate::app::app_state::test_support;
use crate::app::app_state::test_support::buffer_mut as active_mut;
use crate::app::domain::{
    BufferState, OpenFileAliases, TabManager, TextFormatMetadata, WorkspaceTab,
};
use crate::app::services::session_store::SessionStore;

fn test_app() -> ScratchpadApp {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.keep();
    test_support::test_app(&root)
}

fn app_with_buffer(buffer: BufferState) -> ScratchpadApp {
    let mut app = test_app();
    app.tab_manager = TabManager::for_test_tabs(vec![WorkspaceTab::new(buffer)]);
    app
}

/// A tab holding one unsaved buffer.
fn tab(name: &str, text: &str) -> WorkspaceTab {
    WorkspaceTab::new(BufferState::new(name.into(), text.into(), None))
}

/// The active buffer's text.
fn active_text(app: &ScratchpadApp) -> String {
    test_support::buffer(app).text()
}

fn pending(app: &ScratchpadApp, request: u64) -> bool {
    app.state
        .background_io
        .pending_background_actions
        .contains_key(&request)
}

#[test]
fn forgetting_history_rejects_a_delayed_reopen_result() {
    let mut app = app_with_buffer(BufferState::new("live".into(), "live text".into(), None));
    let closed = tab("closed", "closed text");
    let document = closed.active_buffer().temp_id.clone();
    app.state.background_io.insert_pending_background_action(
        731,
        PendingBackgroundAction::ReopenRetained(crate::app::app_state::PendingRetainedOpenAction {
            expected_epoch: app.state.persistence.session_store.history_epoch(),
            document: Some(document),
            node: Some(1),
            select: None,
        }),
    );
    let live = app.tab_manager.active_tab().unwrap().active_buffer().id;
    assert!(crate::app::app_state::workspace::mutation::clear_text_history(&mut app, &[live]));
    app.apply_retained_reopened_result(731, Ok((Box::new(closed), None)));
    assert_eq!(app.tab_manager.tabs.len(), 1);
    assert_eq!(active_text(&app), "live text");
}

#[test]
fn a_delayed_commit_acknowledges_only_its_captured_activity() {
    use crate::app::services::session_store::{
        SessionCaptureAck,
        activity::{ActivityEvent, ActivityKind},
    };
    let mut app = app_with_buffer(BufferState::new("live".into(), "text".into(), None));
    let buffer = app.tab_manager.active_tab().unwrap().active_buffer();
    let first = ActivityEvent::new(ActivityKind::Opened, buffer);
    let later = ActivityEvent::new(ActivityKind::Closed, buffer);
    let sequence = later.sequence;
    app.state.background_io.insert_pending_background_action(
        981,
        PendingBackgroundAction::PersistSession(
            crate::app::app_state::PendingSessionPersistAction {
                close: None,
                acknowledgement: SessionCaptureAck {
                    activity_sequences: vec![first.sequence],
                    ..SessionCaptureAck::default()
                },
            },
        ),
    );
    app.state.persistence.pending_activity = vec![first, later];
    app.tab_manager.mark_session_dirty();
    app.apply_session_persisted_result(981, Ok(()));
    assert_eq!(app.state.persistence.pending_activity.len(), 1);
    assert_eq!(app.state.persistence.pending_activity[0].sequence, sequence);
    assert!(app.tab_manager.session_dirty);
}

#[test]
fn background_wait_reports_timeout_instead_of_claiming_completion() {
    let mut app = test_app();
    let timeout = std::time::Duration::ZERO;
    assert!(app.wait_for_background_io_idle_timeout(timeout));
    app.state.background_io.insert_pending_background_action(
        999,
        PendingBackgroundAction::OpenTabs(PendingOpenTabsAction {
            accumulator: crate::app::services::file_controller::OpenBatchSummary::default(),
            or_new: false,
        }),
    );
    assert!(!app.wait_for_background_io_idle_timeout(timeout));
    app.state
        .background_io
        .pending_background_actions
        .remove(&999);
    assert!(app.wait_for_background_io_idle_timeout(timeout));
}

#[test]
fn text_metadata_result_updates_matching_buffer_and_clears_pending_action() {
    let buffer = BufferState::new("sample.txt".to_owned(), "one".to_owned(), None);
    let buffer_id = buffer.id;
    let revision = buffer.document_revision();
    let mut app = app_with_buffer(buffer);
    app.state.background_io.insert_pending_background_action(
        42,
        PendingBackgroundAction::RefreshTextMetadata(PendingTextMetadataAction {
            buffer_id,
            revision,
        }),
    );
    let mut format = TextFormatMetadata::utf8_for_new_file("one\ntwo");
    format.refresh_from_text("one\ntwo");

    app.apply_text_metadata_refreshed_result(
        42,
        buffer_id,
        revision,
        Ok((
            crate::app::domain::buffer::BufferLength {
                bytes: 7,
                chars: 7,
                lines: 2,
            },
            2,
            crate::app::domain::TextArtifactSummary::default(),
            format,
        )),
    );

    assert!(!pending(&app, 42));
    assert_eq!(
        app.tab_manager.tabs.as_slice()[0]
            .active_buffer()
            .format
            .line_ending_counts
            .lf,
        1,
        "the refreshed format is applied"
    );
}

#[test]
fn stale_encoding_compliance_result_clears_action_without_mutating_buffer() {
    let buffer = BufferState::new("sample.txt".to_owned(), "plain".to_owned(), None);
    let buffer_id = buffer.id;
    let stale_revision = buffer.document_revision().saturating_add(1);
    let mut app = app_with_buffer(buffer);
    app.state.background_io.insert_pending_background_action(
        7,
        PendingBackgroundAction::RefreshEncodingCompliance(PendingEncodingComplianceAction {
            buffer_id,
            revision: stale_revision,
            encoding_name: "UTF-8".to_owned(),
            superseded: std::sync::Arc::default(),
        }),
    );

    app.apply_encoding_compliance_refreshed_result(7, buffer_id, stale_revision, Ok(Some(true)));

    assert!(!pending(&app, 7));
    assert!(
        !app.tab_manager.tabs.as_slice()[0]
            .active_buffer()
            .has_non_compliant_characters
    );
}

#[test]
fn partial_open_tabs_result_keeps_action_until_terminal_result() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("opened.txt");
    let buffer = BufferState::new(
        "opened.txt".to_owned(),
        "opened".to_owned(),
        Some(path.clone()),
    );
    let mut app = test_app();
    app.state.background_io.insert_pending_background_action(
        3,
        PendingBackgroundAction::OpenTabs(PendingOpenTabsAction {
            accumulator: crate::app::services::file_controller::OpenBatchSummary::default(),
            or_new: false,
        }),
    );

    let loaded = LoadedPathResult {
        missing: false,
        retained_tab: None,
        path,
        disk_state: None,
        result: Ok(buffer),
    };
    app.apply_paths_loaded_result(3, (vec![loaded], true), &mut OpenFileAliases::default());

    assert!(pending(&app, 3));
    assert_eq!(app.tab_manager.tabs.as_slice().len(), 2);
}

#[test]
fn progressive_session_hydration_replaces_matching_cold_shell_after_index_shift() {
    let directory = tempfile::tempdir().unwrap();
    let store = SessionStore::new(directory.path().join("session"));
    let tabs = [
        tab("visible.txt", "visible"),
        tab("hidden.txt", "hidden body"),
    ];
    store.persist(&tabs, 0, 16.0, false).unwrap();

    let mut streamed_tabs = Vec::new();
    let mut cold_payload = None;
    store
        .load_streaming(
            |_, _| true,
            |tab_index, tab, cold_session_tab| {
                if let Some(tab) = cold_session_tab {
                    cold_payload = Some(tab);
                }
                streamed_tabs.push((tab_index, tab));
                true
            },
        )
        .unwrap();
    streamed_tabs.sort_by_key(|(tab_index, _)| *tab_index);

    let mut app = test_app();
    app.state.persistence.session_store = store.clone();
    app.tab_manager
        .set_tabs(streamed_tabs.into_iter().map(|(_, tab)| tab).collect(), 0);
    let cold_payload = cold_payload.unwrap();
    app.tab_manager
        .set_cold_session_tab(1, cold_payload.clone());
    app.state.background_io.insert_pending_background_action(
        77,
        PendingBackgroundAction::HydrateSessionTab(PendingSessionHydrationAction {
            progressive: true,
            expected_buffer_ids: cold_session_tab_buffer_ids(&cold_payload),
        }),
    );

    app.tab_manager.insert_tab(0, tab("new.txt", "new"));
    let (hydrated_tab, restore_status) = store.restore_cold_session_tab(cold_payload).unwrap();
    app.apply_session_tab_hydrated_result(77, 1, Ok((Box::new(hydrated_tab), restore_status)));

    assert!(!pending(&app, 77));
    assert!(app.tab_manager.cold_session_tabs().is_empty());
    assert_eq!(
        app.tab_manager.tabs.as_slice()[2].active_buffer().text(),
        "hidden body"
    );
}

#[test]
fn failed_hydration_keeps_cold_recovery_payload() {
    let mut app = app_with_buffer(BufferState::new("recover".into(), "original".into(), None));
    let cold = crate::app::services::session_store::cold_tab_from_workspace_tab(
        &app.tab_manager.tabs.as_slice()[0],
    );
    let expected_buffer_ids = cold_session_tab_buffer_ids(&cold);
    app.tab_manager.set_cold_session_tab(0, cold);
    app.state.background_io.insert_pending_background_action(
        78,
        PendingBackgroundAction::HydrateSessionTab(PendingSessionHydrationAction {
            progressive: true,
            expected_buffer_ids,
        }),
    );
    app.apply_session_tab_hydrated_result(78, 0, Err("corrupt recovery content".into()));
    assert!(app.tab_manager.cold_session_tabs().contains_key(&0));
    assert_eq!(
        app.tab_manager.tabs.as_slice()[0].active_buffer().text(),
        "original"
    );
    assert!(app.state.status.current.is_some());
    assert!(!pending(&app, 78));
}

#[test]
fn unknown_background_result_is_ignored() {
    let mut app = test_app();
    let original_tabs = app.tab_manager.tabs.as_slice().len();

    app.apply_paths_loaded_result(999, (Vec::new(), false), &mut OpenFileAliases::default());
    app.apply_session_persisted_result(999, Err("ignored".to_owned()));

    assert_eq!(app.tab_manager.tabs.as_slice().len(), original_tabs);
    assert!(app.state.status.current.is_none());
}

#[test]
fn timeline_cold_hydration_runs_conflict_search_and_restore_status_updates() {
    use crate::app::services::{
        file_service::FileService,
        session_store::{RestoreStatus, RestoreStatusLevel, activity::ActivityKind},
    };
    for missing in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("tracked.txt");
        std::fs::write(&path, "saved").unwrap();
        let mut app = test_support::test_app(root.path());
        let mut buffer = FileService::buffer_from_observed(
            &path,
            FileService::read_observed_file(&path).unwrap(),
        );
        buffer
            .document_mut()
            .replace_exact_with_history("local unsaved");
        buffer.is_dirty = true;
        let id = buffer.temp_id.clone();
        let tab = WorkspaceTab::new(buffer);
        let cold = crate::app::services::session_store::cold_tab_from_workspace_tab(&tab);
        let store = app.state.persistence.session_store.clone();
        store.persist(&[tab], 0, 14.0, false).unwrap();
        // Obtain a real unloaded shell using the streaming restore API.
        let mut shell = None;
        store
            .load_streaming(
                |_, _| true,
                |_, tab, _| {
                    shell = Some(tab);
                    true
                },
            )
            .unwrap();
        let mut shell = shell.unwrap();
        shell.active_buffer_mut().replace_text(String::new());
        app.tab_manager.set_tabs(vec![shell], 0);
        app.tab_manager.set_cold_session_tab(0, cold.clone());
        if missing {
            std::fs::remove_file(&path).unwrap();
        } else {
            std::fs::write(&path, "external").unwrap();
        }
        let (tab, _) = store.restore_cold_session_tab(cold).unwrap();
        app.state.search_state.panel.open = true;
        app.state.search_state.runtime.dirty = false;
        app.state.background_io.insert_pending_background_action(
            736,
            PendingBackgroundAction::ReopenRetained(
                crate::app::app_state::PendingRetainedOpenAction {
                    expected_epoch: store.history_epoch(),
                    document: Some(id),
                    node: None,
                    select: None,
                },
            ),
        );
        app.apply_retained_reopened_result(
            736,
            Ok((
                Box::new(tab),
                Some(RestoreStatus {
                    level: RestoreStatusLevel::Warning,
                    message: "Hydration warning".into(),
                }),
            )),
        );
        app.wait_for_background_io_idle();
        assert!(app.tab_manager.cold_session_tabs().is_empty());
        assert!(app.state.search_state.runtime.dirty);
        let mut statuses = app.state.status.history.iter();
        assert!(statuses.any(|entry| entry.text == "Hydration warning"));
        let kind = if missing {
            ActivityKind::Missing
        } else {
            ActivityKind::DiskConflict
        };
        let mut activity = app.state.persistence.pending_activity.iter();
        assert!(
            activity.any(|event| event.kind == kind),
            "missing: {missing}"
        );
        assert_eq!(active_text(&app), "local unsaved", "missing: {missing}");
    }
}

#[test]
fn large_prepared_paste_publishes_atomically_and_undo_keeps_the_original_text() {
    use crate::app::domain::{CharCursor, CursorRange};
    let mut app = app_with_buffer(BufferState::new("paste".into(), "base".into(), None));
    let selection = CursorRange::one(CharCursor::new(0));
    app.tab_manager.active_tab_mut().unwrap().layout.views_mut()[0].cursor_range = Some(selection);
    let text = "λ🦀\n".repeat(50_000);
    assert!(crate::app::app_state::workspace::editing::insert_text_in_active_view(&mut app, &text));
    assert_eq!(active_text(&app), "base");
    assert!(app.wait_for_background_io_idle_timeout(std::time::Duration::from_secs(10)));
    let buffer = active_mut(&mut app);
    let normalized = crate::app::domain::buffer::normalize_inserted_text_line_endings(
        &text,
        buffer.format.preferred_line_ending_style(),
    )
    .into_owned();
    assert_eq!(buffer.text(), format!("{normalized}base"));
    assert!(buffer.is_dirty);
    buffer.undo_last_text_operation().unwrap();
    assert_eq!(buffer.text(), "base");
}

#[test]
fn raw_bulk_input_respects_focus_shortcuts_and_pointer_target_changes() {
    use eframe::egui::{Context, Event, Key, Modifiers, PointerButton, Pos2, RawInput};
    let mut app = app_with_buffer(BufferState::new("paste".into(), "base".into(), None));
    let ctx = Context::default();
    crate::app::shortcut_tooltips::sync_context(
        &ctx,
        crate::app::platform::PlatformProfile::LinuxGeneric,
        &crate::app::services::settings_store::ShortcutSettings::default(),
    );
    let tab = app.tab_manager.active_tab().unwrap();
    let view_id = tab.layout.active_view_id();
    let editor = crate::app::ui::widget_ids::surface_role(
        ("native_editor", view_id),
        crate::app::ui::widget_ids::WidgetRole::TextEdit,
    );
    let other = crate::app::ui::widget_ids::ctx_key("search-query-test");
    let key = |key, modifiers| Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    for (focus, event, intercepted) in [
        (other, Event::Copy, false),
        (editor, key(Key::O, Modifiers::CTRL), false),
        (
            editor,
            Event::PointerButton {
                pos: Pos2::ZERO,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
            false,
        ),
        (editor, key(Key::V, Modifiers::CTRL), true),
        (editor, key(Key::Insert, Modifiers::SHIFT), true),
    ] {
        ctx.memory_mut(|memory| memory.request_focus(focus));
        let mut input = RawInput {
            events: vec![event, Event::Paste("x".repeat(300_000))],
            ..Default::default()
        };
        app.intercept_bulk_text_input(&ctx, &mut input);
        assert_eq!(input.events.is_empty(), intercepted);
        let tab = app.tab_manager.active_tab_mut().unwrap();
        let (buffer, view) = tab.buffer_and_view_mut(view_id).unwrap();
        assert_eq!(
            view.deferred_editor_events.len(),
            if intercepted { 2 } else { 0 }
        );
        view.deferred_editor_events.clear();
        assert_eq!(buffer.text(), "base");
        assert!(!buffer.is_preparing_text());
    }
}

#[test]
fn large_prepared_paste_preserves_independent_split_carets() {
    use crate::app::domain::{CharCursor, CursorRange, SplitAxis};
    let mut app = app_with_buffer(BufferState::new("split".into(), "base".into(), None));
    let tab = app.tab_manager.active_tab_mut().unwrap();
    let origin = tab.layout.active_view_id();
    let other = tab.split_active_view(SplitAxis::Vertical).unwrap();
    tab.activate_view(origin);
    for (id, index) in [(origin, 0), (other, 3)] {
        let (buffer, view) = tab.buffer_and_view_mut(id).unwrap();
        view.set_cursor_range_anchored(buffer, CursorRange::one(CharCursor::new(index)));
    }
    let text = "λ".repeat(150_000);
    assert!(crate::app::app_state::workspace::editing::insert_text_in_active_view(&mut app, &text));
    assert!(app.wait_for_background_io_idle_timeout(std::time::Duration::from_secs(10)));
    let layout = &app.tab_manager.active_tab().unwrap().layout;
    let caret = |id| layout.view(id).unwrap().cursor_range.unwrap().primary.index;
    assert_eq!((caret(origin), caret(other)), (150_000, 150_003));
}

#[test]
fn a_close_keeps_input_waiting_for_its_view_to_replay() {
    let mut app = app_with_buffer(BufferState::new("queued".into(), "base".into(), None));
    app.tab_manager.active_tab_mut().unwrap().layout.views_mut()[0]
        .deferred_editor_events
        .push(eframe::egui::Event::Text("kept".into()));
    let closes = crate::app::services::session_manager::plan_tab_closes(&mut app, &[0]);
    assert_eq!(closes.refused.len(), 1);
    assert!(closes.now.is_empty() && closes.after_commit.is_empty());
    assert_eq!(app.tab_manager.tabs.len(), 1);
    let view = &app.tab_manager.active_tab().unwrap().layout.views()[0];
    assert_eq!(view.deferred_editor_events.len(), 1);
}

/// A store-bound buffer over `text`, encoded as windows-1252.
fn store_bound_cp1252_buffer(
    root: &std::path::Path,
    text: &str,
) -> (
    BufferState,
    crate::app::services::session_store::SessionStore,
) {
    use crate::app::domain::{EncodingSource, TextDocument};
    use crate::app::services::chunk_store::ImportContext;
    let path = root.join("typed.txt");
    std::fs::write(&path, text).unwrap();
    let session = SessionStore::new(root.join("store-session"));
    let store = session.chunk_store_handle().unwrap();
    let context = ImportContext {
        store: Some(store.clone()),
        ..Default::default()
    };
    let (document, _) = TextDocument::import_utf8_file(&path, 0, &context).unwrap();
    session.flush_text_chunks().unwrap();
    store.set_limits(0, 0);
    let mut buffer = BufferState::new("typed.txt".into(), String::new(), Some(path));
    *buffer.document_mut() = document;
    buffer.replace_format_without_text_change(TextFormatMetadata::detected(
        text,
        "windows-1252".to_owned(),
        false,
        EncodingSource::Heuristic,
        false,
    ));
    (buffer, session)
}

fn pending_encoding_checks(app: &ScratchpadApp) -> usize {
    let actions = app.state.background_io.pending_background_actions.values();
    let check = |action: &&_| {
        matches!(
            action,
            PendingBackgroundAction::RefreshEncodingCompliance(_)
        )
    };
    actions.filter(check).count()
}

/// Serves every queued analysis request as the lane would and applies the
/// results. Returns how many encoding checks read the whole document.
fn serve_held_analysis_lane(
    app: &mut ScratchpadApp,
    lane: &std::sync::mpsc::Receiver<crate::app::services::background_io::BackgroundIoRequest>,
) -> usize {
    use crate::app::services::background_io::{
        BackgroundIoResult, serve_analysis_request_for_test,
    };
    let mut full_checks = 0;
    while let Ok(request) = lane.try_recv() {
        let Some(result) = serve_analysis_request_for_test(request) else {
            continue;
        };
        if let BackgroundIoResult::EncodingComplianceRefreshed {
            result: Ok(Some(_)),
            ..
        } = &result
        {
            full_checks += 1;
        }
        app.apply_background_io_result(result);
    }
    full_checks
}

fn choose_encoding(app: &mut ScratchpadApp, name: &str) {
    let buffer = active_mut(app);
    let mut format = buffer.format.clone();
    format.encoding_name = name.to_owned();
    buffer.replace_format_without_text_change(format);
}

/// Whether the status is out of date, and what it says.
fn encoding_status(app: &ScratchpadApp) -> (bool, bool) {
    let buffer = app.tab_manager.active_tab().unwrap().active_buffer();
    (
        buffer.encoding_compliance_refresh_needed(),
        buffer.has_non_compliant_characters,
    )
}

#[test]
fn a_document_in_a_unicode_encoding_is_never_read_for_its_encoding_status() {
    let root = tempfile::tempdir().unwrap();
    let (buffer, _session) = store_bound_cp1252_buffer(root.path(), &"text 😀\n".repeat(4096));
    let mut app = app_with_buffer(buffer);
    let lane = app.state.background_io.tx.hold_analysis_lane_for_test();
    app.queue_active_buffer_encoding_compliance_refresh();
    assert_eq!(serve_held_analysis_lane(&mut app, &lane), 1);
    assert_eq!(encoding_status(&app), (false, true));
    for encoding in ["UTF-8", "UTF-16LE", "UTF-16BE"] {
        choose_encoding(&mut app, encoding);
        assert_eq!(encoding_status(&app), (false, false), "{encoding}");
        let caret = crate::app::domain::CursorRange::one(crate::app::domain::CharCursor::new(0));
        for typed in ["é", "\n", "😀"] {
            let buffer = active_mut(&mut app);
            let typed = [(0..0, typed.to_owned())];
            buffer
                .replace_char_ranges_with_undo(&typed, caret, caret)
                .unwrap();
            app.queue_active_buffer_encoding_compliance_refresh();
            assert_eq!(pending_encoding_checks(&app), 0, "{encoding}");
        }
        assert_eq!(encoding_status(&app), (false, false), "{encoding}");
    }
    choose_encoding(&mut app, "windows-1252");
    assert_eq!(encoding_status(&app), (true, false), "asked again");
}

#[test]
fn a_check_that_comes_back_for_another_encoding_is_not_the_answer() {
    let root = tempfile::tempdir().unwrap();
    // Russian: not windows-1252, but windows-1251 and Unicode.
    let (buffer, _session) = store_bound_cp1252_buffer(root.path(), &"текст\n".repeat(4096));
    let mut app = app_with_buffer(buffer);
    let lane = app.state.background_io.tx.hold_analysis_lane_for_test();

    app.queue_active_buffer_encoding_compliance_refresh();
    choose_encoding(&mut app, "UTF-8");
    assert_eq!(serve_held_analysis_lane(&mut app, &lane), 1);
    assert_eq!(encoding_status(&app), (false, false));

    choose_encoding(&mut app, "windows-1252");
    app.queue_active_buffer_encoding_compliance_refresh();
    choose_encoding(&mut app, "windows-1251");
    app.queue_active_buffer_encoding_compliance_refresh();
    assert_eq!(pending_encoding_checks(&app), 1, "one at a time");
    assert_eq!(serve_held_analysis_lane(&mut app, &lane), 0, "superseded");
    assert_eq!(encoding_status(&app), (true, false));
    app.queue_active_buffer_encoding_compliance_refresh();
    assert_eq!(serve_held_analysis_lane(&mut app, &lane), 1);
    assert_eq!(encoding_status(&app), (false, false));
}

#[test]
fn an_unreadable_document_is_checked_once_and_a_full_lane_is_asked_again() {
    let root = tempfile::tempdir().unwrap();
    let (buffer, _session) = store_bound_cp1252_buffer(root.path(), &"text 😀\n".repeat(4096));
    let mut app = app_with_buffer(buffer);
    let lane = app.state.background_io.tx.hold_analysis_lane_for_test();
    app.queue_active_buffer_encoding_compliance_refresh();
    serve_held_analysis_lane(&mut app, &lane);
    assert_eq!(encoding_status(&app), (false, true));

    active_mut(&mut app)
        .document()
        .piece_tree()
        .inject_read_failure_for_test();
    choose_encoding(&mut app, "windows-1251");
    app.queue_active_buffer_encoding_compliance_refresh();
    assert_eq!(serve_held_analysis_lane(&mut app, &lane), 0);
    assert_eq!(
        encoding_status(&app),
        (false, true),
        "the last answer stays"
    );
    app.queue_active_buffer_encoding_compliance_refresh();
    assert_eq!(pending_encoding_checks(&app), 0);
    choose_encoding(&mut app, "windows-1252");
    assert_eq!(encoding_status(&app), (true, true), "the next change asks");

    // No worker takes the request.
    drop(lane);
    app.queue_active_buffer_encoding_compliance_refresh();
    assert_eq!(pending_encoding_checks(&app), 0);
    assert_eq!(encoding_status(&app), (true, true), "nothing was checked");
}

/// Typing on a very large file used to queue one full-file encoding check per
/// revision, filling the analysis lane for many seconds. Each buffer now has
/// at most one check queued: a newer revision supersedes it (it stops before
/// reading), and the latest revision is checked once it has come back.
#[test]
fn typing_keeps_one_encoding_check_per_buffer_and_checks_the_latest_revision() {
    const KEYSTROKES: usize = 60;
    // The lane gets a turn every `turn_every` keystrokes (never, while
    // typing, for usize::MAX): it is slower than the typing.
    for turn_every in [usize::MAX, 7] {
        let root = tempfile::tempdir().unwrap();
        let (buffer, _session) =
            store_bound_cp1252_buffer(root.path(), &"plain text\n".repeat(4096));
        assert!(buffer.document().piece_tree().store().is_some());
        let mut app = app_with_buffer(buffer);
        let lane = app.state.background_io.tx.hold_analysis_lane_for_test();
        let mut full_checks = 0;
        for keystroke in 0..KEYSTROKES {
            let typed = if keystroke + 1 == KEYSTROKES {
                "😀"
            } else {
                "é"
            };
            let buffer = active_mut(&mut app);
            let end = buffer.current_file_length().chars;
            let caret =
                crate::app::domain::CursorRange::one(crate::app::domain::CharCursor::new(end));
            buffer
                .replace_char_ranges_with_undo(&[(end..end, typed.to_owned())], caret, caret)
                .unwrap();
            assert!(buffer.encoding_compliance_refresh_needed());
            // What the status bar does every frame.
            app.queue_active_buffer_encoding_compliance_refresh();
            assert_eq!(pending_encoding_checks(&app), 1);
            if keystroke % turn_every == turn_every - 1 {
                full_checks += serve_held_analysis_lane(&mut app, &lane);
            }
        }
        // Typing stopped: frames run until the status is current.
        for _ in 0..4 {
            app.queue_active_buffer_encoding_compliance_refresh();
            full_checks += serve_held_analysis_lane(&mut app, &lane);
        }
        let buffer = app.tab_manager.active_tab().unwrap().active_buffer();
        assert!(!buffer.encoding_compliance_refresh_needed());
        assert!(
            buffer.has_non_compliant_characters,
            "the emoji is not windows-1252"
        );
        assert_eq!(pending_encoding_checks(&app), 0);
        assert_eq!(full_checks, 1, "only the latest revision is read in full");
    }
}
