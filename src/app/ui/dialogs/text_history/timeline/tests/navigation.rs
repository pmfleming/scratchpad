use super::super::{ROW_HEIGHT, shared};
use crate::app::{
    app_state::{
        ScratchpadApp,
        test_support::{Painted, add_tab, app_ui_harness},
    },
    domain::{BufferState, WorkspaceTab},
    services::session_store::{CapturedClosedTab, SessionPersistRequest},
    ui::dialogs::text_history::tests::{app, text},
};
use eframe::egui;
use egui_kittest::kittest::Queryable;

fn settle(h: &mut egui_kittest::Harness<'_, ScratchpadApp>) {
    for _ in 0..200 {
        h.run_steps(2);
        let state = shared(&h.ctx);
        let state = state.lock().unwrap();
        if state.pending.is_none()
            && state.fetched
            && state.reveal_now.is_none()
            && state.jump_end.is_none()
        {
            return;
        }
        drop(state);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    panic!("Timeline did not settle");
}

/// Saves the session of `app` with a closed tab of `closed.txt` holding
/// `edits` history entries after its first text.
fn archive_closed_file(app: &ScratchpadApp, edits: usize) {
    let mut other = BufferState::new("closed.txt".into(), "start".into(), None);
    for i in 0..edits {
        other
            .document_mut()
            .replace_exact_with_history(&format!("closed edit {i}"));
    }
    let tabs = app.tab_manager.tabs.as_slice();
    let mut save = SessionPersistRequest::capture(tabs, 0, 16.0, false);
    let closed = CapturedClosedTab::capture(&WorkspaceTab::new(other), None);
    save.closed_tabs.push(closed);
    let store = &app.state.persistence.session_store;
    store.persist_request(save).unwrap();
}

/// One "Go to latest event" above one "Go to oldest event" in the same
/// column, joined by a connector line, each with its double-caret icon;
/// no Latest label and no Now marker for note.txt. The latest control's
/// rectangle.
fn assert_endpoint_controls(h: &egui_kittest::Harness<'_, ScratchpadApp>) -> egui::Rect {
    assert!(h.query_by_label("Latest").is_none());
    assert_eq!(h.query_all_by_label("Go to latest event").count(), 1);
    assert_eq!(h.query_all_by_label("Go to oldest event").count(), 1);
    assert!(h.query_by_label("Now for note.txt").is_none());
    let top = h.get_by_label("Go to latest event").rect();
    let bottom = h.get_by_label("Go to oldest event").rect();
    assert!(top.top() < bottom.top());
    assert_eq!(top.center().x, bottom.center().x);
    let connector = [
        top.center() + egui::vec2(0.0, 8.0),
        bottom.center() - egui::vec2(0.0, 8.0),
    ];
    let shapes = &h.output().shapes;
    assert!(shapes.iter().any(|s| {
        matches!(&s.shape, egui::Shape::LineSegment { points, .. } if *points == connector)
    }));
    let painted = Painted::of(shapes);
    for icon in [
        egui_phosphor::CARET_DOUBLE_UP,
        egui_phosphor::CARET_DOUBLE_DOWN,
    ] {
        let mut texts = painted.texts.iter();
        assert!(texts.any(|(_, t)| t.galley.text() == icon), "{icon}");
    }
    top
}

/// Clicks `label` and waits for the timeline to settle.
fn click_settled(h: &mut egui_kittest::Harness<'_, ScratchpadApp>, label: &str) {
    h.get_by_label(label).click();
    settle(h);
}

#[test]
fn endpoints_and_now_scroll_across_pages_without_navigating_or_selecting() {
    let root = tempfile::tempdir().unwrap();
    let app = app(root.path());
    archive_closed_file(&app, 220);
    let mut h = app_ui_harness(app);
    click_settled(&mut h, "Timeline");
    let before = text(h.state());
    let now = super::super::navigation::active_now(h.state()).unwrap().id;
    let top = assert_endpoint_controls(&h);
    click_settled(&mut h, "Go to oldest event");
    {
        let state = shared(&h.ctx);
        let state = state.lock().unwrap();
        assert!(state.next.is_none());
        assert_eq!(state.rows.len(), 222);
        assert!(state.offset + state.viewport_height >= state.rows.len() as f32 * ROW_HEIGHT - 0.5);
    }
    assert_eq!(text(h.state()), before);
    click_settled(&mut h, "Go to latest event");
    h.run_steps(3);
    assert_eq!(shared(&h.ctx).lock().unwrap().offset, 0.0);
    click_settled(&mut h, "Go to Now");
    h.run_steps(3);
    assert!(h.query_by_label("Now for note.txt").is_some());
    assert!(h.query_by_label("Go to Now").is_none());
    assert_eq!(text(h.state()), before);
    let active = super::super::navigation::active_now(h.state()).unwrap();
    assert_eq!(active.id, now);
    assert!(shared(&h.ctx).lock().unwrap().selected.is_none());
    for circle in Painted::of(&h.output().shapes).circles {
        assert!((circle.center.x - top.center().x).abs() < 0.5);
    }
}

#[test]
fn now_tracks_document_navigation_file_switching_and_empty_root() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app(root.path());
    let mut other = BufferState::new("other.txt".into(), "base".into(), None);
    other
        .document_mut()
        .replace_exact_with_history("other edit");
    add_tab(&mut app, other);
    let mut h = app_ui_harness(app);
    h.get_by_label("Timeline").click();
    settle(&mut h);
    let first = h.get_by_label("Now for note.txt").rect();
    assert!(h.query_by_label("Now for other.txt").is_none());
    let buffer = h
        .state()
        .tab_manager
        .active_tab()
        .unwrap()
        .active_buffer()
        .id;
    let ctx = h.ctx.clone();
    assert!(super::super::super::navigate(
        &ctx,
        h.state_mut(),
        buffer,
        2
    ));
    h.run_steps(3);
    assert_ne!(h.get_by_label("Now for note.txt").rect(), first);
    assert!(super::super::super::navigate(
        &ctx,
        h.state_mut(),
        buffer,
        3
    ));
    h.run_steps(3);
    assert_eq!(h.get_by_label("Now for note.txt").rect(), first);
    h.state_mut().tab_manager.set_active_tab_index_clamped(1);
    h.run_steps(3);
    assert!(h.query_by_label("Now for note.txt").is_none());
    assert!(h.query_by_label("Now for other.txt").is_some());
    h.state_mut()
        .tab_manager
        .active_tab_mut()
        .unwrap()
        .active_buffer_mut()
        .navigate_history(0)
        .unwrap();
    h.run_steps(3);
    assert!(h.query_by_label("Now for other.txt").is_none());
    assert!(h.query_by_label("Now: Empty document").is_some());
    assert!(h.query_by_label("Go to Now").is_none());
}
