mod file_picker;
mod redraw;
mod scrubbing;

use super::{HistoryUi, active_buffer, navigate, presentation, rect_key, state_key, style};
use crate::app::app_state::test_support::{buffer as active, buffer_mut as active_mut};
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
