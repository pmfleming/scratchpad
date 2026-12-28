use super::{
    CONTROL_CHAR_ICON, HIDDEN_CONTROL_CHAR_ICON, STATUS_PATH_MIN_WIDTH, StatusBarItem,
    StatusBarItemKind, StatusBarPathLayout, artifact_icon, plain_text_icon_color,
    status_attention_color, status_bar_path_layout, status_cursor_range,
};
use crate::app::app_state::test_support::{test_app, ui_harness};
use crate::app::domain::{BufferState, EditorViewState, SplitAxis, WorkspaceTab};
use crate::app::services::{chunk_store::Health, session_manager};
use crate::app::ui::editor_content::native_editor::{CharCursor, CursorRange};
use eframe::egui;
use egui_kittest::kittest::Queryable;

#[test]
fn zoom_status_opens_scrubber_tracks_the_active_pane_and_is_hidden_in_settings() {
    let root = tempfile::tempdir().unwrap();
    let mut app = test_app(root.path());
    let mut tab = WorkspaceTab::new(BufferState::new("note".into(), "text".into(), None));
    let first = tab.layout.active_view_id();
    let second = tab.split_active_view(SplitAxis::Vertical).unwrap();
    tab.layout.view_mut(first).unwrap().set_zoom_factor(1.25);
    tab.activate_view(first);
    app.tab_manager.set_tabs(vec![tab], 0);
    let mut harness = ui_harness(egui::vec2(1600.0, 300.0), app, super::show_status_bar);
    assert!(
        harness
            .query_by_role_and_label(egui::Role::Button, "125%")
            .is_none()
    );
    harness
        .get_by_role_and_label(egui::Role::Label, "125%")
        .click();
    harness.run();
    assert!(!harness.state().state.chrome.showing_settings());
    assert_eq!(harness.state().state.dialogs.zoom_scrubber, Some(first));
    assert_eq!(
        harness
            .state()
            .tab_manager
            .active_tab()
            .unwrap()
            .layout
            .view(first)
            .unwrap()
            .zoom_factor(),
        1.25
    );
    harness
        .state_mut()
        .tab_manager
        .active_tab_mut()
        .unwrap()
        .activate_view(second);
    harness.run();
    harness.get_by_role_and_label(egui::Role::Label, "100%");
    assert!(harness.query_by_label("125%").is_none());
    crate::app::commands::handle_command(
        harness.state_mut(),
        crate::app::commands::AppCommand::Settings(
            crate::app::commands::SettingsCommand::OpenSettings,
        ),
    );
    harness.run();
    assert!(harness.query_by_label("100%").is_none());
}

#[test]
fn a_disk_that_does_not_answer_is_shown_until_a_while_after_it_does() {
    let root = tempfile::tempdir().unwrap();
    let app = test_app(root.path());
    let session = app.state.persistence.session_store.clone();
    let store = session.chunk_store_handle().unwrap();
    let chunk = store.seal(std::sync::Arc::new("stored text".into()), 1);
    session.flush_text_chunks().unwrap();
    store.set_limits(0, 0);
    let mut harness = ui_harness(egui::vec2(1600.0, 300.0), app, super::show_status_bar);
    let disk = store.disk_answers_for_test();
    let silent = disk.write().unwrap();
    std::thread::scope(|scope| {
        let reading = scope.spawn(|| chunk.load(false, true).is_ok());
        while harness.query_by_label("Waiting for the disk…").is_none() {
            assert!(!reading.is_finished());
            std::thread::sleep(std::time::Duration::from_millis(5));
            harness.run_steps(1);
        }
        drop(silent);
        assert!(reading.join().unwrap());
    });
    harness.run_steps(1);
    assert!(harness.query_by_label("Waiting for the disk…").is_none());
    assert!(harness.query_by_label_contains(" s for the disk").is_some());
}

#[test]
fn status_prefers_live_cursor_over_pending_cursor() {
    let mut view = EditorViewState::new(1);
    view.cursor_range = Some(CursorRange::two(0, 8));
    view.pending_cursor_range = Some(CursorRange::one(CharCursor::new(3)));

    assert_eq!(status_cursor_range(&view), Some(CursorRange::two(0, 8)));
}

#[test]
fn light_plain_text_icon_is_dark_enough_to_see() {
    let color = plain_text_icon_color(false);

    assert!(color.r() < 80);
    assert!(color.g() < 90);
    assert!(color.b() < 100);
}

#[test]
fn light_status_attention_color_is_readable_on_light_status_bar() {
    let color = status_attention_color(false);

    assert!(color.r() < 180);
    assert!(color.g() < 130);
    assert!(color.b() < 40);
}

#[test]
fn dark_status_attention_color_stays_warm_without_neon_yellow() {
    let color = status_attention_color(true);

    assert!(color.r() >= 220);
    assert!(color.g() >= 170);
    assert!(color.b() >= 60);
    assert!(color.b() < 140);
}

#[test]
fn control_character_status_uses_conventional_marker() {
    assert_eq!(artifact_icon(false, true).0, HIDDEN_CONTROL_CHAR_ICON);
    assert_eq!(artifact_icon(true, true).0, CONTROL_CHAR_ICON);
}

#[test]
fn visible_control_character_status_uses_readable_attention_color() {
    assert_eq!(artifact_icon(true, false).2, status_attention_color(false));
    assert_eq!(artifact_icon(true, true).2, status_attention_color(true));
}

#[test]
fn narrow_status_bar_drops_items_from_the_left() {
    let items = [
        status_item(StatusBarItemKind::LineCount, 40.0),
        status_item(StatusBarItemKind::Cursor, 40.0),
        status_item(StatusBarItemKind::Settings, 40.0),
    ];

    assert_eq!(
        status_bar_path_layout(STATUS_PATH_MIN_WIDTH + 120.0, STATUS_PATH_MIN_WIDTH, &items),
        StatusBarPathLayout {
            visible_start: 0,
            path_width: STATUS_PATH_MIN_WIDTH,
        }
    );
    assert_eq!(
        status_bar_path_layout(STATUS_PATH_MIN_WIDTH + 80.0, STATUS_PATH_MIN_WIDTH, &items),
        StatusBarPathLayout {
            visible_start: 1,
            path_width: STATUS_PATH_MIN_WIDTH,
        }
    );
    assert_eq!(
        status_bar_path_layout(STATUS_PATH_MIN_WIDTH + 40.0, STATUS_PATH_MIN_WIDTH, &items),
        StatusBarPathLayout {
            visible_start: 2,
            path_width: STATUS_PATH_MIN_WIDTH,
        }
    );
}

#[test]
fn path_width_stays_pinned_while_items_disappear() {
    let items = [
        status_item(StatusBarItemKind::LineCount, 40.0),
        status_item(StatusBarItemKind::Cursor, 40.0),
    ];

    for (available, visible_start, path_width) in [
        (200.0, 0, 120.0),
        (180.0, 0, 100.0),
        (160.0, 1, 100.0),
        (120.0, 2, 100.0),
    ] {
        assert_eq!(
            status_bar_path_layout(available, 100.0, &items),
            StatusBarPathLayout {
                visible_start,
                path_width,
            },
            "{available}"
        );
    }
    // Only once every item is hidden does the path shrink below its floor.
    assert_eq!(
        status_bar_path_layout(80.0, 100.0, &items[..1]),
        StatusBarPathLayout {
            visible_start: 1,
            path_width: 80.0,
        }
    );
}

fn status_item(kind: StatusBarItemKind, width: f32) -> StatusBarItem {
    StatusBarItem { kind, width }
}

#[test]
fn storage_warning_is_visible_in_settings_and_empty_workspaces_at_narrow_width() {
    for settings in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let mut app = test_app(root.path());
        app.tab_manager.set_tabs(Vec::new(), 0);
        if settings {
            app.state
                .chrome
                .set_active_surface(crate::app::app_state::AppSurface::Settings);
        }
        app.state
            .persistence
            .session_store
            .chunk_store_handle()
            .unwrap()
            .set_health(Health::Unavailable("injected writer failure".into()));
        session_manager::poll_storage_health(&mut app);
        let harness = ui_harness(egui::vec2(400., 300.), app, super::show_status_bar);
        assert!(
            harness
                .query_by_label("Session not saving. Text is in memory only.")
                .is_some()
        );
        assert!(harness.query_by_label("Start new session").is_some());
    }
}

#[test]
fn a_document_whose_file_does_not_exist_yet_is_a_new_file() {
    use crate::app::app_state::test_support::{buffer_mut, note, test_app_with_tabs};
    let root = tempfile::tempdir().unwrap();
    let tab = WorkspaceTab::new(note("new.md", ""));
    let mut app = test_app_with_tabs(root.path(), vec![tab]);
    let buffer = buffer_mut(&mut app);
    buffer.path = Some(root.path().join("new.md"));
    buffer.observed_disk_missing = true;
    let label = |app: &crate::app::app_state::ScratchpadApp| {
        let details = super::collect_active_status_details(app, true).unwrap();
        details.disk.label
    };
    assert_eq!(label(&app), "New file");
    buffer_mut(&mut app).is_dirty = true;
    assert_eq!(label(&app), "Unsaved edits");
}

#[test]
fn an_unchanged_line_is_looked_through_once_and_an_unreadable_one_is_no_panic() {
    use crate::app::app_state::test_support::{buffer_mut, note, test_app_with_tabs};
    use crate::app::domain::buffer::take_tab_character_scans;
    let root = tempfile::tempdir().unwrap();
    let tab = crate::app::domain::WorkspaceTab::new(note("line", "one line"));
    let mut app = test_app_with_tabs(root.path(), vec![tab]);
    app.set_session_persist_on_drop(false);
    let available = |app: &crate::app::app_state::ScratchpadApp| {
        let details = super::collect_active_status_details(app, true).unwrap();
        details.control_chars.is_available
    };
    let _ = take_tab_character_scans();
    assert!(!available(&app) && !available(&app));
    assert_eq!(take_tab_character_scans(), 1, "one look for two frames");
    buffer_mut(&mut app).document_mut().insert_direct(3, "\t");
    assert!(available(&app) && available(&app));
    assert_eq!(take_tab_character_scans(), 1, "one for the edit");

    let buffer = buffer_mut(&mut app);
    buffer.document_mut().insert_direct(0, "x");
    buffer
        .document()
        .piece_tree()
        .inject_read_failure_for_test();
    assert!(!available(&app));
}

#[test]
fn a_large_table_on_screen_is_said_in_the_status_bar() {
    let _metrics = crate::app::capacity_metrics::markdown_work_guard();
    let root = tempfile::tempdir().unwrap();
    let mut app = test_app(root.path());
    let table = |rows: usize| format!("| a | b |\n|---|---|\n{}", "| 1 | 2 |\n".repeat(rows));
    for (rows, large) in [(3_000, false), (6_000, true)] {
        let text = format!("{}\n{}", table(rows), "after\n".repeat(200));
        let mut buffer = BufferState::new("table.md".into(), text, None);
        buffer.markdown = true;
        app.tab_manager.set_tabs(vec![WorkspaceTab::new(buffer)], 0);
        let mut harness = crate::app::app_state::test_support::app_ui_harness(app);
        let drawn = |app: &crate::app::app_state::ScratchpadApp| {
            let view = app.tab_manager.active_tab().unwrap().layout.active_view();
            view.unwrap().drawn_grids.is_some()
        };
        let started = std::time::Instant::now();
        while !drawn(harness.state()) {
            assert!(started.elapsed().as_secs() < 20, "the table is drawn");
            let _ = harness
                .state_mut()
                .wait_for_background_io_idle_timeout(std::time::Duration::from_millis(20));
            harness.run();
        }
        harness.run();
        let label = harness.query_by_label("Large table");
        assert_eq!(label.is_some(), large, "{rows} rows");
        if let Some(label) = label {
            label.hover();
            harness.run();
            harness
                .get_by_label("This table has 6001 rows and 2 columns. Working in it may be slow.");
            let state = harness.state_mut();
            let tab = state.tab_manager.active_tab_mut().unwrap();
            let id = tab.layout.active_view_id();
            let view = tab.layout.view_mut(id).unwrap();
            // Laid out, but above the first line in view.
            view.layout_cache.note_visible_lines(6_003..6_040);
            assert!(super::model::large_table_text(view).is_none());
            view.layout_cache.note_visible_lines(0..40);
            assert!(super::model::large_table_text(view).is_some());
        }
        app = test_app(root.path());
    }
}
