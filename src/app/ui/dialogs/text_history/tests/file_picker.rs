//! The history file picker: its search, keys and dismissal, choosing an
//! open or a closed file, and how its search field looks.
use super::super::{active_buffer, focus_id};
use super::{app, click, press, text, ui_state, window};
use crate::app::app_state::test_support::{
    FieldShot, add_tab, app_ui_harness, apply_test_theme, assert_search_field_shots,
    buffer as active, field_looks,
};
use crate::app::domain::{BufferState, CursorRange, WorkspaceTab};
use eframe::egui;
use egui_kittest::kittest::Queryable;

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
    let texts = [
        ("", "Find files by name or path"),
        ("note", "note"),
        (long, long),
    ];
    let mut shots = Vec::new();
    for (scale, dark, typed, shown) in field_looks(&texts) {
        // A session folder per app: the app before may still hold the
        // session store, and a restore it makes fail opens Status over
        // the picker.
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
        shots.push(FieldShot::of(&h, scale, context, field, shown, background));
    }
    assert_search_field_shots(&shots, &FILE_SEARCH_FIELDS);
}
