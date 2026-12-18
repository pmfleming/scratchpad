mod display;
mod navigation;
use super::{
    Action, ROW_HEIGHT, RowState, State, apply, model, paint_row, presentation, row_change,
};
use crate::app::{
    app_state::{
        ScratchpadApp,
        test_support::{add_tab, app_ui_harness},
    },
    domain::{
        BufferState, CharCursor, CursorRange, WorkspaceTab,
        buffer::{OperationRecord, TextDocumentEditOperation},
    },
    services::session_store::timeline::{TimelineKind, TimelineRow},
    theme,
    ui::dialogs::text_history::tests::{app, click, press, text},
};
use eframe::egui;
use egui_kittest::kittest::Queryable;

/// The active buffer of `app`.
fn active(app: &mut ScratchpadApp) -> &mut BufferState {
    app.tab_manager
        .active_tab_mut()
        .unwrap()
        .active_buffer_mut()
}

/// Types `ch` at `at` as one edit operation, as the editor records it.
fn type_char(app: &mut ScratchpadApp, at: usize, ch: &str) {
    let doc = active(app).document_mut();
    doc.insert_direct(at, ch);
    let cursor = |at| CursorRange::one(CharCursor::new(at));
    doc.push_edit_operation(OperationRecord {
        previous_cursor: cursor(at),
        next_cursor: cursor(at + 1),
        edits: vec![TextDocumentEditOperation {
            start_char: at,
            deleted_text: String::new(),
            inserted_text: ch.into(),
            deleted_spans: Vec::new(),
        }],
    });
}

/// Typing coalesces into one row whose identity stays and whose cursor
/// moves forward each time; navigating the history changes nothing.
fn assert_typing_keeps_one_row(app: &mut ScratchpadApp, index: &mut model::LiveRows) {
    let mut identity = None;
    let mut previous = 0;
    for (at, ch) in ["a", "b", "c"].into_iter().enumerate() {
        type_char(app, at, ch);
        assert!(index.update(app, "").1, "{ch}");
        assert_eq!(index.rows.len(), 1, "{ch}");
        let row = index.rows.values().next().unwrap();
        assert_eq!(*identity.get_or_insert(row.id()), row.id(), "{ch}");
        assert!(row.cursor.sequence > previous, "{ch}");
        previous = row.cursor.sequence;
    }
    active(app).navigate_history(0).unwrap();
    assert!(!index.update(app, "").1);
    assert_eq!(index.rows.len(), 1);
}

#[test]
fn live_index_moves_coalesced_edits_without_changing_row_identity_or_tracking_navigation() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app(root.path());
    let typing = BufferState::new("typing.txt".into(), String::new(), None);
    app.tab_manager.set_tabs(vec![WorkspaceTab::new(typing)], 0);
    let mut index = model::LiveRows::default();
    assert_typing_keeps_one_row(&mut app, &mut index);
    // A rename moves the row; the filter matches the new name only.
    let path = root.path().join("renamed.txt");
    let buffer = active(&mut app);
    buffer.name = "renamed.txt".into();
    buffer.set_path(Some(path.clone()));
    assert!(index.update(&app, "").1);
    let row = index.rows.values().next().unwrap();
    assert_eq!(row.name, "renamed.txt");
    assert_eq!(row.path.as_deref(), path.to_str());
    assert!(!index.update(&app, "").1);
    assert!(index.update(&app, "typing").1);
    assert!(index.rows.is_empty());
    assert!(index.update(&app, "renamed").1);
    assert_eq!(index.rows.len(), 1);
    // A loading preview retires the row until it is loaded again.
    active(&mut app).is_loading_preview = true;
    let (loaded, changed) = index.update(&app, "renamed");
    assert!(changed && loaded.is_empty() && index.rows.is_empty());
    assert_eq!(index.retired.len(), 1);
    active(&mut app).is_loading_preview = false;
    assert!(index.update(&app, "renamed").1);
    assert_eq!(index.rows.len(), 1);
    assert!(!index.update(&app, "renamed").1);
    // A cleared history leaves no row.
    active(&mut app).document_mut().clear_operation_history();
    assert!(index.update(&app, "renamed").1);
    assert!(index.rows.is_empty());
}

#[test]
fn timeline_keyboard_selects_across_files_and_first_typed_event_reaches_editor() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app(root.path());
    let mut other = BufferState::new("other.txt".into(), "start".into(), None);
    other
        .document_mut()
        .replace_exact_with_history("other edited");
    add_tab(&mut app, other);
    let mut h = app_ui_harness(app);
    click(&mut h, "Timeline");
    h.get_by_label("Replace with \"other edited\" · other.txt")
        .click();
    h.run_steps(3);
    assert_eq!(text(h.state()), "other edited");
    press(&mut h, egui::Key::End);
    assert_eq!(text(h.state()), "one");
    assert_eq!(
        h.state().tab_manager.tabs.as_slice()[1]
            .active_buffer()
            .text(),
        "other edited"
    );
    press(&mut h, egui::Key::Enter);
    assert_eq!(text(h.state()), "one");
    h.event(egui::Event::Text("X".into()));
    h.run_steps(3);
    assert!(text(h.state()).contains('X'));
}

#[test]
fn selecting_a_closed_edit_loads_one_document_then_seeks_without_writing_the_file() {
    use crate::app::services::{
        file_service::FileService,
        session_store::{CapturedClosedTab, SessionPersistRequest},
    };
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("closed.txt");
    std::fs::write(&path, "saved").unwrap();
    let mut app = app(root.path());
    let mut buffer = FileService::build_buffer_from_file_content(
        &path,
        FileService::read_file(&path).unwrap(),
        Some(FileService::read_disk_state(&path).unwrap()),
    );
    buffer.document_mut().replace_exact_with_history("unsaved");
    buffer.is_dirty = true;
    let id = buffer.temp_id.clone();
    let mut split = WorkspaceTab::new(buffer);
    split
        .open_buffer_as_split(
            BufferState::new("sibling".into(), "sibling text".into(), None),
            crate::app::domain::SplitAxis::Vertical,
            true,
            0.5,
        )
        .unwrap();
    let mut save = SessionPersistRequest::capture(app.tab_manager.tabs.as_slice(), 0, 16.0, false);
    save.closed_tabs
        .push(CapturedClosedTab::capture(&split, None));
    app.state
        .persistence
        .session_store
        .persist_request(save)
        .unwrap();
    std::fs::write(&path, "external").unwrap();
    apply(
        &egui::Context::default(),
        &mut app,
        Action {
            operation: None,
            document: id.clone(),
            node: Some(2),
            inspect: false,
        },
    );
    crate::app::app_state::test_support::wait_for_background_io(&mut app);
    let buffer = app.tab_manager.active_tab().unwrap().active_buffer();
    assert_eq!(buffer.temp_id, id);
    assert_eq!(buffer.text(), "unsaved");
    assert_eq!(app.tab_manager.active_tab().unwrap().buffers().count(), 1);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external");
    crate::app::services::session_manager::persist_session_now(&mut app).unwrap();
    assert!(
        app.state
            .persistence
            .session_store
            .closed_tabs()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn viewport_anchor_stays_on_its_row_when_new_activity_arrives() {
    let root = tempfile::tempdir().unwrap();
    let app = app(root.path());
    let mut state = State::default();
    state.live.update(&app, "");
    state.rebuild();
    let row = state.live.rows.values().next().unwrap().clone();
    state.anchor = Some((row.id(), 7.0));
    let mut newest = row.clone();
    newest.cursor.sequence += 100;
    newest.cursor.node += 100;
    state.live.rows.insert(newest.cursor.clone(), newest);
    state.rebuild();
    let index = state.rows.iter().position(|r| r.id() == row.id()).unwrap();
    assert_eq!(state.offset, index as f32 * ROW_HEIGHT + 7.0);
}

#[test]
fn informational_rows_are_static_and_keyboard_selection_skips_them() {
    use crate::app::services::session_store::activity::{ActivityEvent, ActivityKind};
    let root = tempfile::tempdir().unwrap();
    let mut app = app(root.path());
    let event = ActivityEvent::new(
        ActivityKind::Opened,
        app.tab_manager.active_tab().unwrap().active_buffer(),
    );
    app.state.persistence.pending_activity.push(event);
    let mut h = app_ui_harness(app);
    click(&mut h, "Timeline");
    assert!(
        h.query_by_role_and_label(egui::accesskit::Role::Button, "Opened · note.txt")
            .is_none()
    );
    h.get_by_label("Opened · note.txt").hover();
    h.run_steps(3);
    assert_eq!(text(h.state()), "two");
    click(&mut h, "Opened · note.txt");
    assert_eq!(text(h.state()), "two");
    press(&mut h, egui::Key::End);
    assert_eq!(text(h.state()), "one");
    press(&mut h, egui::Key::Home);
    assert_eq!(text(h.state()), "two");
}

#[test]
fn closing_or_persisting_preserves_loaded_pages_and_the_reading_anchor() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app(root.path());
    let ctx = egui::Context::default();
    let mut state = State::default();
    state.refresh(&app, "", &ctx);
    state.pending = None;
    state.fetched = true;
    state.next = None;
    state.limit = 1;
    let row = state.live.rows.values().next().unwrap().clone();
    state.anchor = Some((row.id(), 3.0));
    state.rebuild();
    app.tab_manager.set_tabs(Vec::new(), 0);
    state.refresh(&app, "", &ctx);
    assert!(state.persisted.values().any(|r| r.id() == row.id()));
    assert!(state.rows.iter().any(|r| r.id() == row.id()));
    assert!(state.offset >= 3.0);
    app.state.persistence.session_store.invalidate_history();
    state.refresh(&app, "", &ctx);
    assert!(state.persisted.is_empty());
    assert!(state.anchor.is_none());
}

#[test]
fn edit_presentation_matches_live_closed_and_reopened_history() {
    use crate::app::domain::buffer::PieceSource;
    use crate::app::services::session_store::{CapturedClosedTab, SessionPersistRequest};
    use egui_phosphor as icons;

    let root = tempfile::tempdir().unwrap();
    let mut app = app(root.path());
    let cases = [
        ("", "hello", PieceSource::Edit, "hello", icons::PLUS),
        ("hello", "", PieceSource::Edit, "hello", icons::MINUS),
        (
            "",
            "pasted",
            PieceSource::Paste,
            "pasted",
            icons::CLIPBOARD_TEXT,
        ),
        ("cut", "", PieceSource::Cut, "cut", icons::SCISSORS),
        ("old", "new", PieceSource::Edit, "new", icons::SWAP),
        (
            "old",
            "new",
            PieceSource::SearchReplace,
            "Replace match",
            icons::MAGNIFYING_GLASS,
        ),
        (
            "old",
            "disk",
            PieceSource::External,
            "External changes loaded",
            icons::ARROWS_CLOCKWISE,
        ),
        ("", "\r\n", PieceSource::Edit, "newline", icons::PLUS),
        (
            "",
            "   ",
            PieceSource::Paste,
            "3 spaces",
            icons::CLIPBOARD_TEXT,
        ),
        ("\t\t", "", PieceSource::Cut, "2 tabs", icons::SCISSORS),
        (
            "",
            "\n",
            PieceSource::SearchReplace,
            "newline",
            icons::MAGNIFYING_GLASS,
        ),
    ];
    let mut originals = Vec::new();
    let mut save = SessionPersistRequest::capture(app.tab_manager.tabs.as_slice(), 0, 16.0, false);
    for (i, (before, after, source, _, _)) in cases.iter().enumerate() {
        let buffer = action_buffer(i, before, after, *source);
        save.closed_tabs.push(CapturedClosedTab::capture(
            &WorkspaceTab::new(buffer.clone()),
            None,
        ));
        originals.push(buffer);
    }
    app.state
        .persistence
        .session_store
        .persist_request(save)
        .unwrap();
    let stored = app
        .state
        .persistence
        .session_store
        .timeline_page(None, vec![], String::new())
        .unwrap();
    let ctx = egui::Context::default();
    for (original, (_, _, _, expected, icon)) in originals.iter().zip(cases) {
        let node = original.document().history_now();
        let row = stored
            .rows
            .iter()
            .find(|r| r.cursor.document == original.temp_id && r.node() == Some(node))
            .unwrap();
        apply(
            &ctx,
            &mut app,
            Action {
                operation: None,
                document: original.temp_id.clone(),
                node: Some(node),
                inspect: false,
            },
        );
        crate::app::app_state::test_support::wait_for_background_io(&mut app);
        let reopened = app.tab_manager.active_tab().unwrap().active_buffer();
        assert_eq!(reopened.temp_id, original.temp_id);
        assert_eq!(reopened.text(), original.text());
        assert_edit_presentation(&ctx, original, reopened, row, expected, icon);
    }
}

fn assert_edit_presentation(
    ctx: &egui::Context,
    original: &BufferState,
    reopened: &BufferState,
    row: &TimelineRow,
    expected: &str,
    icon: &str,
) {
    use crate::app::domain::buffer::PieceSource;
    use egui_phosphor as icons;
    let TimelineKind::Edit(source) = row.kind else {
        panic!("expected an edit");
    };
    let node = row.cursor.node;
    assert_eq!(
        row.summary,
        original
            .document()
            .history_entries()
            .last()
            .unwrap()
            .summary
    );
    for dark in [false, true] {
        ctx.set_visuals(if dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        });
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let live = presentation::change(ui, original, node);
            let closed = row_change(ui, row).unwrap();
            let restored = presentation::change(ui, reopened, node);
            let color = match source {
                PieceSource::Paste => theme::diff_add(ui),
                PieceSource::Cut => theme::diff_del(ui),
                PieceSource::Edit if icon == icons::PLUS => theme::diff_add(ui),
                PieceSource::Edit if icon == icons::MINUS => theme::diff_del(ui),
                _ => theme::tab_selected_accent(ui),
            };
            for change in [&live, &closed, &restored] {
                assert_eq!(change.display_title(), expected);
                assert_eq!(change.icon, icon);
                assert_eq!(change.color, color);
                assert_eq!(change.title, live.title);
            }
            paint_row(
                ui,
                row,
                &RowState {
                    closed: true,
                    ..RowState::default()
                },
            );
        });
        output.textures_delta.clear();
        assert!(
            output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == expected)),
            "missing compact title {expected}"
        );
        assert!(
            output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == icon)),
            "missing action icon"
        );
    }
}

fn action_buffer(
    i: usize,
    before: &str,
    after: &str,
    source: crate::app::domain::buffer::PieceSource,
) -> BufferState {
    let mut buffer = BufferState::new(format!("action-{i}"), before.into(), None);
    buffer
        .document_mut()
        .replace_char_ranges_with_source(
            &[(0..before.chars().count(), after.into())],
            CursorRange::default(),
            CursorRange::default(),
            source,
        )
        .unwrap();
    buffer
}

#[test]
fn replacement_group_expands_its_edits_and_undo_reverts_both_files() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app(root.path());
    app.tab_manager.set_tabs(
        vec![
            WorkspaceTab::new(BufferState::new("first".into(), "foo".into(), None)),
            WorkspaceTab::new(BufferState::new("second".into(), "foo".into(), None)),
        ],
        0,
    );
    app.open_search_and_replace();
    app.set_search_scope(crate::app::app_state::SearchScope::AllOpenTabs);
    app.set_search_query("foo");
    app.set_search_replacement("bar");
    for _ in 0..500 {
        app.poll_search();
        if !app.state.search_state.runtime.searching {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(!app.replace_all_search_matches());
    assert!(app.replace_all_search_matches());
    let (operation, files) = app.state.search_state.replace.last_operation.unwrap();
    let mut state = State::default();
    state.live.update(&app, "");
    for event in &app.state.persistence.pending_activity {
        let row = event.timeline_row();
        state.overlay.insert(row.cursor.clone(), row);
    }
    state.rebuild();
    assert!(state.rows.iter().any(|row| matches!(
        row.kind,
        TimelineKind::Activity(
            crate::app::services::session_store::activity::ActivityKind::ReplaceAll { .. }
        )
    )));
    assert!(
        !state
            .rows
            .iter()
            .any(|row| row.node().is_some() && row.cursor.sequence == operation)
    );
    state.expanded_operations.insert(operation);
    state.rebuild();
    assert_eq!(
        state
            .rows
            .iter()
            .filter(|row| row.node().is_some() && row.cursor.sequence == operation)
            .count(),
        2
    );
    apply(
        &egui::Context::default(),
        &mut app,
        Action {
            operation: Some((operation, files)),
            document: String::new(),
            node: None,
            inspect: false,
        },
    );
    assert!(
        app.tab_manager
            .tabs
            .as_slice()
            .iter()
            .all(|tab| tab.active_buffer().text() == "foo")
    );
}

#[test]
fn keys_move_among_edit_rows_and_enter_keeps_or_takes_the_first() {
    use egui::Key::{ArrowDown, ArrowUp, End, Enter, Home};
    let cases = [
        (ArrowUp, None, 0),
        (ArrowUp, Some(0), 0),
        (ArrowUp, Some(2), 1),
        (ArrowDown, None, 0),
        (ArrowDown, Some(2), 2),
        (Home, Some(2), 0),
        (End, None, 2),
        (Enter, None, 0),
        (Enter, Some(1), 1),
    ];
    for (key, position, expected) in cases {
        assert_eq!(
            super::moved(key, position, 3),
            expected,
            "{key:?} from {position:?}"
        );
    }
}
