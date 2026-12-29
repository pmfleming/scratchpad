use super::show_pending_action_modal;
use crate::app::app_state::{
    ScratchpadApp,
    test_support::{disk_buffer, test_app, ui_harness, wait_for_background_io, write_file},
    workspace,
};
use crate::app::commands::{AppCommand, WorkspaceCommand, handle_command};
use crate::app::domain::{BufferFreshness, BufferState, PendingAction, SplitAxis, WorkspaceTab};
use eframe::egui;
use egui_kittest::{Harness, kittest::Queryable};

fn harness(app: ScratchpadApp) -> Harness<'static, ScratchpadApp> {
    ui_harness(egui::vec2(1100.0, 800.0), app, |ui, app| {
        show_pending_action_modal(ui.ctx(), app);
    })
}

/// A dirty tab for `path`; the file itself is written only when `disk` is set.
fn app_with_tab(
    root: &std::path::Path,
    disk: Option<&str>,
    freshness: BufferFreshness,
) -> ScratchpadApp {
    let path = root.join("notes.txt");
    if let Some(text) = disk {
        std::fs::write(&path, text).unwrap();
    }
    let mut app = test_app(root);
    let mut buffer = BufferState::new("notes.txt".into(), "one\nTWO\nthree".into(), Some(path));
    buffer.is_dirty = true;
    buffer.freshness = freshness;
    app.tab_manager.tabs.as_mut_slice()[0] = WorkspaceTab::new(buffer);
    app
}

fn press(harness: &mut Harness<'static, ScratchpadApp>, key: egui::Key) {
    harness.key_press(key);
    harness.run_steps(2);
}

#[test]
fn unsaved_changes_close_without_saving_or_cancel_with_escape() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app_with_tab(root.path(), None, BufferFreshness::InSync);
    workspace::set_pending_action(&mut app, Some(PendingAction::CloseTab(0)));
    let mut harness = harness(app);
    harness.get_by_role_and_label(egui::Role::Window, "Unsaved changes");
    harness.get_by_label_contains("notes.txt");
    harness.get_by_label("Save");
    press(&mut harness, egui::Key::Escape);
    assert!(workspace::pending_action(harness.state()).is_none());
    assert_eq!(harness.state().tab_manager.tabs.as_slice().len(), 1);

    workspace::set_pending_action(harness.state_mut(), Some(PendingAction::CloseTab(0)));
    harness.run_steps(2);
    harness.get_by_label("Don't save").click();
    harness.run_steps(2);
    // Closing waits for the session write; let it finish.
    crate::app::app_state::test_support::wait_for_background_io(harness.state_mut());
    harness.run_steps(2);
    assert!(workspace::pending_action(harness.state()).is_none());
    assert!(
        harness
            .state()
            .tab_manager
            .tabs
            .iter()
            .all(|tab| tab.active_buffer().name != "notes.txt")
    );
}

#[test]
fn an_untitled_file_offers_save_with_a_picker() {
    let root = tempfile::tempdir().unwrap();
    let mut app = test_app(root.path());
    let mut buffer = BufferState::new("Untitled".into(), "draft".into(), None);
    buffer.is_dirty = true;
    app.tab_manager.tabs.as_mut_slice()[0] = WorkspaceTab::new(buffer);
    workspace::set_pending_action(&mut app, Some(PendingAction::CloseTab(0)));
    let harness = harness(app);
    assert!(harness.query_by_label("Save…").is_some());
    let pending = workspace::pending_action(harness.state());
    assert_eq!(pending, Some(PendingAction::CloseTab(0)));
}

#[test]
fn a_disk_change_shows_the_first_changed_lines() {
    let root = tempfile::tempdir().unwrap();
    let app = app_with_tab(
        root.path(),
        Some("one\ntwo\nthree"),
        BufferFreshness::ConflictOnDisk,
    );
    let view_id = app.tab_manager.tabs.as_slice()[0].layout.active_view_id();
    let mut app = app;
    workspace::set_pending_action(
        &mut app,
        Some(PendingAction::SaveConflict {
            tab_index: 0,
            view_id,
        }),
    );
    let mut harness = harness(app);
    harness.get_by_role_and_label(egui::Role::Window, "Changed on disk");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while harness.query_by_label("+ TWO").is_none() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
        harness.run_steps(1);
    }
    // The panel grows on the frame the diff arrives and its buttons move on
    // the next: a click aimed before that misses "Compare".
    harness.run_steps(2);
    harness.get_by_label("Ln 2");
    harness.get_by_label("- two");
    harness.get_by_label("+ TWO");
    harness.get_by_label("Compare").click();
    harness.run_steps(3);
    harness.get_by_label("This tab");
    press(&mut harness, egui::Key::Escape);
    assert!(workspace::pending_action(harness.state()).is_none());
}

#[test]
fn a_missing_file_can_be_kept_for_later() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app_with_tab(root.path(), None, BufferFreshness::MissingOnDisk);
    let view_id = app.tab_manager.tabs.as_slice()[0].layout.active_view_id();
    workspace::set_pending_action(
        &mut app,
        Some(PendingAction::SaveConflict {
            tab_index: 0,
            view_id,
        }),
    );
    let mut harness = harness(app);
    harness.get_by_role_and_label(egui::Role::Window, "Missing on disk");
    harness.get_by_label("Save as…");
    harness.get_by_label("Recreate");
    harness.get_by_label("Cancel").click();
    harness.run_steps(2);
    assert!(workspace::pending_action(harness.state()).is_none());
    assert_eq!(harness.state().tab_manager.tabs.as_slice().len(), 1);
}

/// An app without a session store to fall back on, so what it closes is gone.
fn closing(root: &std::path::Path, tab: WorkspaceTab) -> Harness<'static, ScratchpadApp> {
    let mut app = test_app(root);
    app.state.persistence.session_restore_failed = true;
    app.tab_manager
        .set_tabs(vec![tab, WorkspaceTab::untitled()], 0);
    let request = WorkspaceCommand::RequestCloseTab { index: 0 };
    assert!(handle_command(&mut app, AppCommand::Workspace(request)));
    let mut harness = harness(app);
    harness.run_steps(2);
    harness
}

fn click(harness: &mut Harness<'static, ScratchpadApp>, label: &str) {
    harness.get_by_label(label).click();
    harness.run_steps(2);
}

/// Lets the saves finish; how many tabs are open then.
fn tabs_after_saving(harness: &mut Harness<'static, ScratchpadApp>) -> usize {
    wait_for_background_io(harness.state_mut());
    harness.run_steps(2);
    harness.state().tab_manager.tabs.len()
}

fn edited(root: &std::path::Path, name: &str) -> BufferState {
    let mut buffer = disk_buffer(&write_file(root, name, "old"), name);
    buffer.is_dirty = true;
    buffer
}

/// `clean.txt`, which is active, `one.txt` and `two.txt` side by side, the
/// last two edited.
fn split(root: &std::path::Path) -> WorkspaceTab {
    let clean = disk_buffer(&write_file(root, "clean.txt", "clean"), "clean");
    let mut tab = WorkspaceTab::new(clean);
    let active = tab.layout.active_view_id();
    for name in ["one.txt", "two.txt"] {
        tab.open_buffer_as_split(edited(root, name), SplitAxis::Vertical, false, 0.5)
            .unwrap();
    }
    tab.activate_view(active);
    tab
}

fn read(root: &std::path::Path, name: &str) -> String {
    std::fs::read_to_string(root.join(name)).unwrap()
}

#[test]
fn closing_a_split_tab_asks_about_each_document_with_changes() {
    let root = tempfile::tempdir().unwrap();
    let mut harness = closing(root.path(), split(root.path()));
    harness.get_by_label_contains("one.txt");
    click(&mut harness, "Don't save");
    harness.get_by_label_contains("two.txt");
    assert_eq!(harness.state().tab_manager.tabs.len(), 2);
    click(&mut harness, "Save");
    assert_eq!(tabs_after_saving(&mut harness), 1);
    assert_eq!(read(root.path(), "one.txt"), "old");
    assert_eq!(read(root.path(), "two.txt"), "two.txt");
}

#[test]
fn saving_one_document_of_a_split_tab_asks_about_the_next() {
    let root = tempfile::tempdir().unwrap();
    let mut harness = closing(root.path(), split(root.path()));
    click(&mut harness, "Save");
    assert_eq!(tabs_after_saving(&mut harness), 2);
    harness.get_by_label_contains("two.txt");
    press(&mut harness, egui::Key::Escape);
    assert_eq!(read(root.path(), "one.txt"), "one.txt");
    assert_eq!(read(root.path(), "two.txt"), "old");

    // A new request asks again about what was given up before.
    let request = WorkspaceCommand::RequestCloseTab { index: 0 };
    handle_command(harness.state_mut(), AppCommand::Workspace(request));
    harness.run_steps(2);
    harness.get_by_label_contains("two.txt");
    click(&mut harness, "Don't save");
    assert_eq!(harness.state().tab_manager.tabs.len(), 1);
}

#[test]
fn a_tab_whose_save_fails_stays_open() {
    let root = tempfile::tempdir().unwrap();
    let mut buffer = edited(root.path(), "ansi.txt");
    buffer
        .document_mut()
        .replace_exact_with_history("\u{1f600}");
    buffer.format.encoding_name = "windows-1252".to_owned();
    let mut harness = closing(root.path(), WorkspaceTab::new(buffer));
    click(&mut harness, "Save");
    assert_eq!(tabs_after_saving(&mut harness), 2);
    let app = harness.state();
    assert!(app.tab_manager.tabs[0].active_buffer().is_dirty);
    let message = &app.state.status.current.as_ref().unwrap().text;
    assert_eq!(message, "Could not save this file.");
    assert_eq!(read(root.path(), "ansi.txt"), "old");
}

#[test]
fn a_document_edited_while_it_is_saved_stays_open() {
    let root = tempfile::tempdir().unwrap();
    let tab = WorkspaceTab::new(edited(root.path(), "a.txt"));
    let mut harness = closing(root.path(), tab);
    let lanes = &mut harness.state_mut().state.background_io.tx;
    let (held, lane) = lanes.hold_path_lane_for_test();
    click(&mut harness, "Save");
    let app = harness.state_mut();
    let buffer = app.tab_manager.tabs.as_mut_slice()[0].active_buffer_mut();
    buffer.document_mut().replace_exact_with_history("more");
    buffer.mark_dirty_after_local_edit();
    let lanes = &mut app.state.background_io.tx;
    lanes.release_path_lane_for_test(&held, &lane);
    assert_eq!(tabs_after_saving(&mut harness), 2);
    assert_eq!(read(root.path(), "a.txt"), "a.txt");
}

#[test]
fn a_tab_whose_file_is_missing_can_be_closed_from_the_prompt() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app_with_tab(root.path(), None, BufferFreshness::MissingOnDisk);
    let view_id = app.tab_manager.tabs[0].layout.active_view_id();
    let missing = PendingAction::SaveConflict {
        tab_index: 0,
        view_id,
    };
    workspace::set_pending_action(&mut app, Some(missing));
    let mut harness = harness(app);
    click(&mut harness, "Close tab");
    assert_eq!(tabs_after_saving(&mut harness), 0);
}
