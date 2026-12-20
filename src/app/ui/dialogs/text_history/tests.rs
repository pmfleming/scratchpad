mod redraw;

use super::{
    HistoryUi, active_buffer, focus_id, history_scrubbing, navigate, presentation, rect_key,
    scrubber, state_key, style,
};
use crate::app::app_state::test_support::{
    Painted, apply_test_theme, assert_recorded_rects, assert_search_icon, buffer as active,
    buffer_mut as active_mut,
};
use crate::app::{
    app_state::{
        ScratchpadApp,
        test_support::{add_tab, app_ui_harness, test_app},
    },
    domain::{BufferState, CursorRange, WorkspaceTab},
};
use eframe::egui;
use egui_kittest::kittest::Queryable;

pub(super) fn app(root: &std::path::Path) -> ScratchpadApp {
    let mut app = test_app(root);
    let mut buffer = BufferState::new("note.txt".into(), "base".into(), None);
    for text in ["one", "two"] {
        let len = buffer.document().piece_tree().len_chars();
        edit(&mut buffer, 0..len, text);
    }
    app.tab_manager.set_tabs(vec![WorkspaceTab::new(buffer)], 0);
    app.state.dialogs.text_history.open();
    app
}

/// Replaces `range` with `text` as one undoable edit.
pub(super) fn edit(buffer: &mut BufferState, range: std::ops::Range<usize>, text: &str) {
    buffer
        .replace_char_ranges_with_undo(
            &[(range, text.into())],
            CursorRange::default(),
            CursorRange::default(),
        )
        .unwrap();
}

pub(super) fn text(app: &ScratchpadApp) -> String {
    app.tab_manager.active_tab().unwrap().active_buffer().text()
}

/// The dialog's UI state as the last frame left it.
fn ui_state(ctx: &egui::Context) -> HistoryUi {
    ctx.data(|d| d.get_temp::<HistoryUi>(state_key())).unwrap()
}

/// The dialog's window as the last frame placed it.
fn window(ctx: &egui::Context) -> egui::Rect {
    ctx.data(|d| d.get_temp::<egui::Rect>(rect_key())).unwrap()
}

/// Presses `key` and settles three frames.
pub(super) fn press<S>(h: &mut egui_kittest::Harness<'_, S>, key: egui::Key) {
    h.key_press(key);
    h.run_steps(3);
}

/// Clicks the node labelled `label` and settles three frames.
pub(super) fn click<S>(h: &mut egui_kittest::Harness<'_, S>, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
}

#[test]
fn now_is_visible_hover_is_inert_and_click_selects_a_state() {
    let root = tempfile::tempdir().unwrap();
    let mut h = app_ui_harness(app(root.path()));
    assert!(h.query_by_label("Now · Replace match").is_some());
    let root_row = h.get_by_label("Empty document");
    h.hover_at(root_row.rect().center());
    h.run_steps(3);
    assert_eq!(text(h.state()), "two");
    click(&mut h, "Empty document");
    assert_eq!(text(h.state()), "");
    assert!(h.query_by_label("Now · Empty document").is_some());
    press(&mut h, egui::Key::ArrowRight);
    assert_eq!(text(h.state()), "base");
    press(&mut h, egui::Key::Escape);
    assert!(!h.state().state.dialogs.text_history.is_open());
    assert_eq!(text(h.state()), "base");
}

#[test]
fn branches_remain_selectable_and_recent_order_ignores_navigation() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app(root.path());
    let buffer = active_mut(&mut app);
    let id = buffer.id;
    let before = buffer.document().last_edit();
    buffer.navigate_history(1).unwrap();
    assert_eq!(before, buffer.document().last_edit());
    edit(buffer, 0..4, "alternate");
    let mut h = app_ui_harness(app);
    assert_eq!(h.query_all_by_label("Collapse branch").count(), 2);
    let ctx = h.ctx.clone();
    assert!(navigate(&ctx, h.state_mut(), id, 3));
    h.run_steps(3);
    assert_eq!(text(h.state()), "two");
    assert!(navigate(&ctx, h.state_mut(), id, 4));
    h.run_steps(3);
    assert_eq!(text(h.state()), "alternate");
}

#[test]
fn history_typing_delivers_first_event_to_editor() {
    let root = tempfile::tempdir().unwrap();
    let mut h = app_ui_harness(app(root.path()));
    h.event(egui::Event::Text("X".into()));
    h.run_steps(3);
    assert!(text(h.state()).contains('X'));
}

#[test]
fn scrubber_shows_only_the_selected_route_and_opens_without_moving_now() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app(root.path());
    app.state.dialogs.text_history.close();
    let buffer = active_mut(&mut app);
    buffer.navigate_history(1).unwrap();
    edit(buffer, 0..4, "branch");
    buffer.undo_last_text_operation().unwrap();
    let mut h = app_ui_harness(app);
    assert_eq!(text(h.state()), "base");
    assert!(h.query_by_label("Now · 1 of 2 changes").is_some());
    assert!(h.state().state.dialogs.history_scrubber.is_open());
    let before = active(h.state()).document().history_now();
    h.run_steps(3);
    assert_eq!(before, active(h.state()).document().history_now());
}

#[test]
fn forget_requires_confirmation_and_keeps_current_text_as_a_new_initial_edit() {
    let root = tempfile::tempdir().unwrap();
    let mut h = app_ui_harness(app(root.path()));
    h.get_by_label("Forget history for note.txt").click();
    h.run_steps(2);
    assert_eq!(text(h.state()), "two");
    assert_eq!(active(h.state()).document().history_entries().len(), 3);
    h.get_by_label("Forget this file's history").click();
    h.run_steps(2);
    let document = active(h.state()).document();
    assert_eq!(document.history_entries().len(), 1);
    assert_eq!(document.history_now(), 1);
    assert_eq!(text(h.state()), "two");
}

#[test]
#[ignore = "manual virtualized History rendering profile"]
fn profile_edit_tree_history_rendering() {
    use std::time::Instant;
    for count in [1_000, 10_000] {
        let root = tempfile::tempdir().unwrap();
        let mut app = app(root.path());
        let document = active_mut(&mut app).document_mut();
        for index in 0..count {
            document.replace_exact_with_history(if index % 2 == 0 { "α" } else { "β" });
        }
        let start = Instant::now();
        let mut h = app_ui_harness(app);
        let opening = start.elapsed();
        let start = Instant::now();
        h.run_steps(20);
        eprintln!(
            "history_ui nodes={count} opening_ms={} warm_frame_us={}",
            opening.as_millis(),
            start.elapsed().as_micros() / 20
        );
    }
}

#[test]
fn timeline_shows_edits_from_unapplied_branches_without_baseline_rows() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app(root.path());
    let original = app.tab_manager.active_tab().unwrap().clone();
    let mut undone = BufferState::new("undone.txt".into(), "initial".into(), None);
    undone.document_mut().replace_exact_with_history("changed");
    undone.navigate_history(0).unwrap();
    let id = undone.id;
    app.tab_manager.set_tabs(
        vec![
            original,
            WorkspaceTab::new(undone),
            WorkspaceTab::new(BufferState::new("empty.txt".into(), String::new(), None)),
        ],
        0,
    );
    let mut h = app_ui_harness(app);
    click(&mut h, "Timeline");
    assert!(h.query_by_label("Now · Empty document").is_none());
    h.get_by_label("Replace with \"changed\" · undone.txt")
        .click();
    h.run_steps(3);
    assert_eq!(active_buffer(h.state()), Some(id));
    assert_eq!(text(h.state()), "changed");
    assert!(ui_state(&h.ctx).all_files);
    click(&mut h, "Inspect branches for undone.txt");
    assert!(!ui_state(&h.ctx).all_files);
    assert!(h.query_by_label("Empty document").is_some());
}

fn scrubber_app(root: &std::path::Path) -> ScratchpadApp {
    let mut app = app(root);
    app.state.dialogs.text_history.close();
    active_mut(&mut app).undo_last_text_operation().unwrap();
    app
}

#[test]
fn scrubber_transport_moves_real_now_and_open_history_keeps_it() {
    let root = tempfile::tempdir().unwrap();
    let mut h = app_ui_harness(scrubber_app(root.path()));
    assert_eq!(text(h.state()), "one");
    assert!(!h.ctx.memory(|m| m.has_focus(scrubber::focus_id())));
    for (button, expected) in [
        ("Go to start (Home)", ""),
        ("Next change (→)", "base"),
        ("Go to end (End)", "two"),
        ("Previous change (←)", "one"),
    ] {
        h.get_by_label(button).click();
        h.run_steps(3);
        assert_eq!(text(h.state()), expected);
        assert!(h.ctx.memory(|m| m.has_focus(scrubber::focus_id())));
    }
    assert!(h.query_by_label("Close scrubber").is_none());
    click(&mut h, "Open in History");
    assert!(h.state().state.dialogs.text_history.is_open());
    assert!(!h.state().state.dialogs.history_scrubber.is_open());
    assert_eq!(text(h.state()), "one");
    press(&mut h, egui::Key::Escape);
    assert_eq!(text(h.state()), "one");
}

#[test]
fn scrubber_hover_is_inert_and_drag_updates_editor_before_release() {
    let root = tempfile::tempdir().unwrap();
    let mut h = app_ui_harness(scrubber_app(root.path()));
    let track = h.get_by_label("History position").rect();
    assert!(track.width() > 300.0);
    let start = egui::pos2(track.left() + 7.0, track.center().y);
    let end = egui::pos2(track.right() - 7.0, track.center().y);
    h.hover_at(start);
    h.run_steps(3);
    assert_eq!(text(h.state()), "one");
    h.drag_at(start);
    h.run_steps(3);
    assert_eq!(text(h.state()), "");
    assert!(history_scrubbing(&h.ctx, h.state()));
    h.hover_at(end);
    h.run_steps(3);
    assert_eq!(text(h.state()), "two");
    let tab = h.state().tab_manager.active_tab().unwrap();
    let buffer = tab.active_buffer();
    assert_eq!(buffer.document().history_now(), 3);
    assert_eq!(buffer.document().history_entries().len(), 3);
    assert_eq!(
        tab.layout
            .active_view()
            .unwrap()
            .latest_display_snapshot_revision,
        Some(buffer.document_revision())
    );
    assert!(h.ctx.input(|i| i.pointer.any_down()));
    h.drop_at(end);
    h.run_steps(3);
    assert!(!history_scrubbing(&h.ctx, h.state()));
    assert_eq!(text(h.state()), "two");
    press(&mut h, egui::Key::Escape);
    assert!(!h.state().state.dialogs.history_scrubber.is_open());
    assert_eq!(text(h.state()), "two");
}

#[test]
fn scrubber_drag_cancels_on_file_switch_even_without_an_initial_seek() {
    let root = tempfile::tempdir().unwrap();
    let mut app = scrubber_app(root.path());
    add_tab(
        &mut app,
        BufferState::new("other.txt".into(), "untouched".into(), None),
    );
    app.state.dialogs.history_scrubber.open();
    let mut h = app_ui_harness(app);
    let track = h.get_by_label("History position").rect();
    let thumb = egui::pos2(
        track.left() + 7.0 + (track.width() - 14.0) * 2.0 / 3.0,
        track.center().y,
    );
    h.hover_at(thumb);
    h.drag_at(thumb);
    h.run_steps(3);
    assert_eq!(text(h.state()), "one");
    h.state_mut().tab_manager.set_active_tab_index_clamped(1);
    h.hover_at(egui::pos2(track.left() + 7.0, track.center().y));
    h.run_steps(3);
    assert_eq!(text(h.state()), "untouched");
    assert!(!history_scrubbing(&h.ctx, h.state()));
    h.drop_at(thumb);
    h.run_steps(3);
    click(&mut h, "Go to start (Home)");
    assert_eq!(text(h.state()), "");
}

#[test]
fn editing_from_scrubber_preserves_first_event_and_old_continuation() {
    let root = tempfile::tempdir().unwrap();
    let mut h = app_ui_harness(scrubber_app(root.path()));
    click(&mut h, "Go to start (Home)");
    h.event(egui::Event::Text("X".into()));
    h.run_steps(3);
    assert_eq!(text(h.state()), "X");
    assert!(!h.state().state.dialogs.history_scrubber.is_open());
    let buffer = active_mut(h.state_mut());
    buffer.navigate_history(3).unwrap();
    assert_eq!(buffer.text(), "two");
}

#[test]
fn scroll_to_now_changes_only_the_viewport() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app(root.path());
    for i in 0..80 {
        active_mut(&mut app)
            .document_mut()
            .replace_exact_with_history(&format!("change {i}"));
    }
    let mut h = app_ui_harness(app);
    let now = h.get_by_label("Now · Replace with \"change 79\"").rect();
    h.hover_at(now.center());
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -2500.0),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
    });
    h.run_steps(10);
    let before = text(h.state());
    h.get_by_label("Scroll to Now").click();
    h.run_steps(10);
    assert_eq!(text(h.state()), before);
    assert!(h.query_by_label("Scroll to Now").is_none());
    assert!(
        h.query_by_label("Now · Replace with \"change 79\"")
            .is_some()
    );
}

#[test]
fn whitespace_labels_are_display_only() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app(root.path());
    let last = |buffer: &BufferState| {
        let entries = buffer.document().history_entries();
        entries.last().unwrap().summary.clone()
    };
    let buffer = active_mut(&mut app);
    edit(buffer, 3..3, "\r\n");
    let summary = last(buffer);
    let h = app_ui_harness(app);
    assert!(h.query_by_label("Now · Insert newline").is_some());
    assert_eq!(last(active(h.state())), summary);
}

#[test]
fn scrubber_accessibility_actions_use_the_same_navigation() {
    let root = tempfile::tempdir().unwrap();
    let mut h = app_ui_harness(scrubber_app(root.path()));
    h.get_by_label("History position").set_value_accesskit(0.0);
    h.run_steps(3);
    assert_eq!(text(h.state()), "");
    h.get_by_label("History position").increment_accesskit();
    h.run_steps(3);
    assert_eq!(text(h.state()), "base");
    h.get_by_label("History position").decrement_accesskit();
    h.run_steps(3);
    assert_eq!(text(h.state()), "");
}

#[test]
fn file_picker_search_and_enter_restore_history_navigation_focus() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app(root.path());
    let other = BufferState::new("other.txt".into(), "other text".into(), None);
    let id = other.id;
    add_tab(&mut app, other);
    let mut h = app_ui_harness(app);
    click(&mut h, "Choose history file");
    h.event(egui::Event::Text("other".into()));
    h.run_steps(3);
    assert!(egui::Popup::is_any_open(&h.ctx));
    assert!(
        h.query_by_role_and_label(egui::accesskit::Role::Button, "other.txt")
            .is_some()
    );
    press(&mut h, egui::Key::Enter);
    assert!(!egui::Popup::is_any_open(&h.ctx));
    assert_eq!(active_buffer(h.state()), Some(id));
    assert_eq!(text(h.state()), "other text");
    assert!(h.ctx.memory(|m| m.has_focus(focus_id())));
    press(&mut h, egui::Key::Home);
    assert_eq!(text(h.state()), "");
}

#[test]
fn collapsed_branch_is_display_only_and_reveals_now_when_navigated_into() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app(root.path());
    let buffer = active_mut(&mut app);
    let id = buffer.id;
    buffer.navigate_history(1).unwrap();
    edit(buffer, 0..4, "alternate");
    let mut h = app_ui_harness(app);
    h.get_all_by_label("Collapse branch")
        .last()
        .unwrap()
        .click();
    h.run_steps(3);
    assert_eq!(text(h.state()), "alternate");
    assert!(h.query_by_label("Expand branch").is_some());
    let ctx = h.ctx.clone();
    assert!(navigate(&ctx, h.state_mut(), id, 3));
    h.run_steps(3);
    assert_eq!(text(h.state()), "two");
    assert!(h.query_by_label("Expand branch").is_none());
    assert!(h.query_by_label("Now · Replace match").is_some());
    h.get_all_by_label("Collapse branch")
        .last()
        .unwrap()
        .click();
    h.run_steps(3);
    assert!(h.query_by_label("Now · Replace match").is_none());
    h.get_by_label("Scroll to Now").click();
    h.run_steps(5);
    assert_eq!(text(h.state()), "two");
    assert!(h.query_by_label("Now · Replace match").is_some());
}

#[test]
fn picker_escape_and_outside_dismissal_keep_history_and_restore_navigation() {
    let root = tempfile::tempdir().unwrap();
    let mut h = app_ui_harness(app(root.path()));
    for escape in [true, false] {
        click(&mut h, "Choose history file");
        h.event(egui::Event::Text("missing file".into()));
        h.run_steps(3);
        if escape {
            h.key_press(egui::Key::Escape);
        } else {
            let panel = window(&h.ctx);
            let at = panel.left_top() + egui::vec2(8.0, 8.0);
            h.hover_at(at);
            h.drag_at(at);
            h.run_steps(1);
            h.drop_at(at);
        }
        h.run_steps(3);
        assert!(h.state().state.dialogs.text_history.is_open());
        assert!(!egui::Popup::is_any_open(&h.ctx));
        assert!(ui_state(&h.ctx).search.is_empty());
        assert!(h.ctx.memory(|m| m.has_focus(focus_id())));
        press(&mut h, egui::Key::Home);
        assert_eq!(text(h.state()), "");
    }
}

#[test]
fn selecting_current_file_keeps_caret_and_visible_row_click_does_not_recenter() {
    use crate::app::domain::CharCursor;
    let root = tempfile::tempdir().unwrap();
    let mut h = app_ui_harness(app(root.path()));
    let tab = h.state_mut().tab_manager.active_tab_mut().unwrap();
    let view_id = tab.layout.active_view_id();
    let (buffer, view) = tab.buffer_and_view_mut(view_id).unwrap();
    let selection = CursorRange::one(CharCursor::new(3));
    view.set_cursor_range_anchored(buffer, selection);
    view.set_pending_cursor_range_anchored(buffer, selection);
    h.run_steps(3);
    click(&mut h, "Choose history file");
    h.get_by_role_and_label(egui::accesskit::Role::Button, "note.txt")
        .click();
    h.run_steps(3);
    let layout = &h.state().tab_manager.active_tab().unwrap().layout;
    assert_eq!(layout.active_view().unwrap().cursor_range, Some(selection));
    click(&mut h, "This file");
    let row = h.get_by_label("Empty document").rect();
    click(&mut h, "Empty document");
    assert_eq!(
        h.get_by_label("Now · Empty document").rect().top(),
        row.top()
    );
}

#[test]
fn forget_is_named_per_visible_file_and_is_reset_by_filter_or_close() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app(root.path());
    let original_id = active_buffer(&app).unwrap();
    add_tab(
        &mut app,
        BufferState::new("other.txt".into(), "other".into(), None),
    );
    let mut h = app_ui_harness(app);
    click(&mut h, "This file");
    click(&mut h, "Forget history for note.txt");
    assert!(h.query_by_label("Forget history for note.txt?").is_some());
    click(&mut h, "Timeline");
    assert!(h.query_by_label("Forget this file's history").is_none());
    assert!(h.query_by_label("Forget history for note.txt").is_none());
    assert!(ui_state(&h.ctx).forget.is_none());
    let original = h.state().tab_manager.buffer_by_id(original_id).unwrap();
    assert_eq!(original.document().history_entries().len(), 3);
    h.ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<HistoryUi>(state_key())
            .search
            .clear();
    });
    click(&mut h, "This file");
    click(&mut h, "Forget history for note.txt");
    let before = window(&h.ctx).height();
    press(&mut h, egui::Key::Escape);
    h.state_mut().state.dialogs.text_history.open();
    h.run_steps(3);
    assert!(h.query_by_label("Forget this file's history").is_none());
    assert!((window(&h.ctx).height() - before).abs() < 2.0);
}

#[test]
fn file_picker_reopens_the_requested_document_from_a_split_archive() {
    use crate::app::{
        domain::SplitAxis,
        services::session_store::{CapturedClosedTab, SessionPersistRequest},
    };
    let root = tempfile::tempdir().unwrap();
    let app = app(root.path());
    let mut archived = WorkspaceTab::new(BufferState::new(
        "first-closed.txt".into(),
        "first closed".into(),
        None,
    ));
    let requested = archived.active_buffer().temp_id.clone();
    archived
        .open_buffer_as_split(
            BufferState::new("second-closed.txt".into(), "second closed".into(), None),
            SplitAxis::Vertical,
            true,
            0.5,
        )
        .unwrap();
    let mut save = SessionPersistRequest::capture(app.tab_manager.tabs.as_slice(), 0, 16.0, false);
    save.closed_tabs
        .push(CapturedClosedTab::capture(&archived, None));
    let store = &app.state.persistence.session_store;
    store.persist_request(save).unwrap();
    let mut h = app_ui_harness(app);
    h.get_by_label("Choose history file").click();
    for _ in 0..100 {
        h.run_steps(1);
        if h.query_by_role_and_label(egui::accesskit::Role::Button, "first-closed.txt")
            .is_some()
        {
            break;
        }
        std::thread::yield_now();
    }
    h.get_by_role_and_label(egui::accesskit::Role::Button, "first-closed.txt")
        .click();
    h.run_steps(2);
    crate::app::app_state::test_support::wait_for_background_io(h.state_mut());
    h.run_steps(5);
    assert_eq!(active(h.state()).temp_id, requested);
    assert_eq!(text(h.state()), "first closed");
    assert!(!ui_state(&h.ctx).all_files);
}

#[test]
fn old_edit_dates_and_operation_icons_preserve_meaning_without_wrapper_quotes() {
    use chrono::TimeZone;
    let now = chrono::Local
        .with_ymd_and_hms(2026, 11, 4, 12, 0, 0)
        .single()
        .unwrap();
    let earlier = chrono::Local
        .with_ymd_and_hms(2026, 11, 3, 11, 36, 0)
        .single()
        .unwrap();
    assert_eq!(
        presentation::clock_at(earlier.timestamp() as u64, now),
        "Nov 3"
    );
    assert_eq!(presentation::clock_at(now.timestamp() as u64, now), "12:00");
    let root = tempfile::tempdir().unwrap();
    let mut h = app_ui_harness(app(root.path()));
    h.event(egui::Event::Paste("quoted \"text\"".into()));
    h.run_steps(3);
    let buffer = h.state().tab_manager.active_tab().unwrap().active_buffer();
    h.ctx
        .run_ui(egui::RawInput::default(), |ui| {
            let change = presentation::change(ui, buffer, buffer.document().history_now());
            assert_eq!(change.icon, egui_phosphor::CLIPBOARD_TEXT);
            assert_eq!(change.display_title(), "quoted \"text\"");
        })
        .drop_without_applying_deltas();
}

#[test]
fn confirmation_resizes_its_footer_without_resizing_history_or_leaving_a_gap() {
    let root = tempfile::tempdir().unwrap();
    let mut h = app_ui_harness(app(root.path()));
    let key = style::window::footer_height_key("history.footer");
    let normal = h.ctx.data(|d| d.get_temp::<f32>(key)).unwrap();
    let before = window(&h.ctx);
    click(&mut h, "Forget history for note.txt");
    assert!(h.ctx.data(|d| d.get_temp::<f32>(key)).unwrap() > normal);
    assert!((window(&h.ctx).height() - before.height()).abs() < 1.0);
    click(&mut h, "Cancel");
    assert!((h.ctx.data(|d| d.get_temp::<f32>(key)).unwrap() - normal).abs() < 1.0);
}

mod performance;

/// The file search's rect (min x, min y, width, height) at each scale, as
/// it was before it had a magnifying glass.
const FILE_SEARCH_FIELDS: [(f32, [f32; 4]); 2] = [
    (1.0, [756.0, 158.0, 400.0, 28.0]),
    (1.5, [380.34375, 86.34375, 400.0, 28.0]),
];

/// The file search of the history file picker shows a magnifying glass
/// before its hint and its text (one longer than the field too), in both
/// themes and at two scales, and keeps its size and place.
#[test]
fn the_file_search_shows_a_magnifying_glass_before_its_hint_and_its_text() {
    let long = "a search far longer than the field it is typed into, which scrolls it";
    let mut shots = Vec::new();
    for (scale, dark) in [(1.0, true), (1.0, false), (1.5, true), (1.5, false)] {
        for (typed, shown) in [
            ("", "Find files by name or path"),
            ("note", "note"),
            (long, long),
        ] {
            let root = tempfile::tempdir().unwrap();
            let mut h = app_ui_harness(app(root.path()));
            h.ctx.set_pixels_per_point(scale);
            apply_test_theme(&h.ctx, dark);
            h.run_steps(2);
            click(&mut h, "Choose history file");
            h.event(egui::Event::Text(typed.into()));
            h.run_steps(3);
            let mut fields = h.query_all_by_role(egui::Role::TextInput);
            let field = fields.next().expect("the file search").rect();
            assert!(fields.next().is_none(), "one text field");
            let background = h.ctx.global_style().visuals.text_edit_bg_color();
            let context = format!("{typed:?} at x{scale}, dark {dark}");
            let named = h.query_by_label_contains(egui_phosphor::MAGNIFYING_GLASS);
            assert!(named.is_none(), "{context}: the icon has no name");
            let painted = Painted::of(&h.output().shapes);
            shots.push((context, scale, field, painted, shown, background));
        }
    }
    let rects: Vec<_> = shots.iter().map(|shot| (shot.1, shot.2)).collect();
    assert_recorded_rects(&rects, &FILE_SEARCH_FIELDS);
    for (context, _, field, painted, shown, background) in &shots {
        assert_search_icon(painted, *field, shown, *background, context);
    }
}
