//! The history scrubber: its route, transport, hover, drag and keys, and
//! edits made while it is open.
use super::super::{history_scrubbing, scrubber};
use super::{app, click, edit, press, text};
use crate::app::app_state::ScratchpadApp;
use crate::app::app_state::test_support::{
    add_tab, app_ui_harness, buffer as active, buffer_mut as active_mut,
};
use crate::app::domain::BufferState;
use eframe::egui;
use egui_kittest::kittest::Queryable;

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
