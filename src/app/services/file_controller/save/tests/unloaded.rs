//! Saving restored tabs whose text is still only in the session store: the
//! text is loaded first, so a file is never written from an empty shell.
use super::{
    FileController, SavePathPurpose, ScratchpadApp, WorkspaceTab, read, save_as,
    wait_for_background_io,
};
use crate::app::app_state::test_support::{disk_buffer, partly_loaded_app, write_file};
use crate::app::commands::{AppCommand, FileCommand, handle_command};
use crate::app::domain::{BufferState, SplitAxis};
use crate::app::services::session_store::SessionStore;
use std::path::{Path, PathBuf};

fn edited(root: &Path, name: &str) -> BufferState {
    let mut buffer = disk_buffer(
        &write_file(root, name, "on disk"),
        &format!("edited {name}"),
    );
    buffer.is_dirty = true;
    buffer
}

fn note() -> WorkspaceTab {
    WorkspaceTab::new(BufferState::new("note".into(), "a note".into(), None))
}

/// A loaded note, a tab with `a.txt` and `b.txt` side by side and one with
/// `c.txt`, all three edited and the last two tabs not loaded yet.
fn app_with_unloaded_edits(root: &Path) -> ScratchpadApp {
    let mut split = WorkspaceTab::new(edited(root, "a.txt"));
    split
        .open_buffer_as_split(edited(root, "b.txt"), SplitAxis::Vertical, false, 0.5)
        .unwrap();
    let last = WorkspaceTab::new(edited(root, "c.txt"));
    partly_loaded_app(root, vec![note(), split, last], 1)
}

fn files(root: &Path) -> [String; 3] {
    ["a.txt", "b.txt", "c.txt"].map(|name| read(&root.join(name)))
}

fn save_all(app: &mut ScratchpadApp) {
    handle_command(app, AppCommand::File(FileCommand::SaveAllFiles));
    wait_for_background_io(app);
}

fn lose_the_session_store(app: &mut ScratchpadApp, root: &Path) {
    app.state.persistence.session_store = SessionStore::new(root.join("elsewhere"));
}

#[test]
fn save_all_writes_the_text_of_tabs_that_were_not_loaded_yet() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app_with_unloaded_edits(root.path());
    save_all(&mut app);
    assert_eq!(
        files(root.path()),
        ["edited a.txt", "edited b.txt", "edited c.txt"]
    );
    assert!(app.tab_manager.cold_session_tabs().is_empty());
    for buffer in app.tab_manager.tabs.iter().flat_map(|tab| tab.buffers()) {
        assert!(!buffer.is_dirty, "{}", buffer.name);
    }
}

#[test]
fn a_tab_that_was_not_loaded_is_saved_under_another_name_with_its_text() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app_with_unloaded_edits(root.path());
    let copy = root.path().join("copy.txt");
    let document = app.tab_manager.tabs[2].active_buffer().id;
    let purpose = SavePathPurpose::SaveAs {
        format_override: None,
    };
    assert!(FileController::save_to_chosen_path(
        &mut app,
        document,
        purpose,
        copy.clone()
    ));
    wait_for_background_io(&mut app);
    assert_eq!(read(&copy), "edited c.txt");
    assert_eq!(read(&root.path().join("c.txt")), "on disk");
}

#[test]
fn a_tab_whose_text_cannot_be_loaded_leaves_its_files_alone() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app_with_unloaded_edits(root.path());
    lose_the_session_store(&mut app, root.path());
    save_all(&mut app);
    assert!(!FileController::save_file_at(&mut app, 2));
    assert!(!FileController::save_file_with_encoding_at(
        &mut app, 2, "UTF-8", None
    ));
    assert!(!FileController::save_conflict_overwrite(&mut app, 2));
    let other: PathBuf = root.path().join("other.txt");
    assert!(!save_as(&mut app, 2, &other));
    assert!(!FileController::rename_tab(&mut app, 2, "other.txt"));
    wait_for_background_io(&mut app);
    assert!(!other.exists());
    assert_eq!(files(root.path()), ["on disk"; 3]);
    assert!(app.state.status.current.is_some());
    assert_eq!(app.tab_manager.cold_session_tabs().len(), 2);
}

#[test]
fn closing_a_tab_loads_the_one_that_becomes_active() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app_with_unloaded_edits(root.path());
    crate::app::app_state::workspace::lifecycle::close_tabs_internal(&mut app, &[0]);
    assert_eq!(app.tab_manager.active_tab_index, 0);
    assert!(!app.tab_manager.cold_session_tabs().contains_key(&0));
    let texts: Vec<_> = app.tab_manager.tabs[0]
        .buffers()
        .map(BufferState::text)
        .collect();
    assert!(texts.contains(&"edited a.txt".to_owned()), "{texts:?}");
}

#[test]
fn a_tab_that_cannot_be_loaded_takes_no_text() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app_with_unloaded_edits(root.path());
    lose_the_session_store(&mut app, root.path());
    crate::app::app_state::workspace::lifecycle::close_tabs_internal(&mut app, &[0]);
    assert!(app.tab_manager.cold_session_tabs().contains_key(&0));
    let mut harness = crate::app::app_state::test_support::app_ui_harness(app);
    harness.event(eframe::egui::Event::Text("typed".into()));
    harness.event(eframe::egui::Event::Paste("pasted".into()));
    harness.run_steps(2);
    let app = harness.state();
    assert_eq!(app.tab_manager.tabs[0].active_buffer().text(), "");
    let views = app.tab_manager.tabs[0].layout.views();
    assert!(
        views
            .iter()
            .all(|view| view.deferred_editor_events.is_empty())
    );
}
