//! More files at once than the path lane once had room for: each is checked
//! and saved, and none is reported as unreadable.
use super::{
    BufferFreshness, FileController, ScratchpadApp, WorkspaceTab, app_with_tabs, buffer_at,
    dirty_saved, read, test_app, wait_for_background_io,
};
use crate::app::app_state::test_support::loaded_buffer;
use crate::app::commands::{AppCommand, WorkspaceCommand, handle_command};
use crate::app::domain::BufferState;
use crate::app::services::session_manager::persist_session_now;
use std::path::{Path, PathBuf};
use std::time::Duration;

const FILES: usize = 30;

fn write_files(root: &Path) -> Vec<PathBuf> {
    let paths = (0..FILES).map(|index| root.join(format!("{index:02}.txt")));
    paths
        .inspect(|path| std::fs::write(path, "saved").unwrap())
        .collect()
}

fn app_with_files(root: &Path, paths: &[PathBuf]) -> ScratchpadApp {
    let tabs = paths.iter().map(|path| loaded_buffer(path));
    app_with_tabs(root, tabs.map(WorkspaceTab::new).collect())
}

fn buffers(app: &ScratchpadApp) -> impl Iterator<Item = &BufferState> {
    let tabs = app.tab_manager.tabs.as_slice().iter();
    tabs.flat_map(|tab| tab.buffers())
}

/// Every open file shows what is on disk, and nothing was said about any.
fn assert_all_checked(app: &ScratchpadApp) {
    assert!(app.state.status.current.is_none());
    assert_eq!(buffers(app).count(), FILES);
    for buffer in buffers(app) {
        let path = buffer.path.as_deref().unwrap();
        assert_eq!(buffer.text(), read(path), "{}", buffer.name);
        assert!(buffer.disk_state.is_some(), "{}", buffer.name);
        assert_ne!(buffer.freshness, BufferFreshness::StaleOnDisk);
    }
}

#[test]
fn restored_tabs_combined_into_one_are_all_checked_against_the_disk() {
    let root = tempfile::tempdir().unwrap();
    let paths = write_files(root.path());
    let mut app = app_with_files(root.path(), &paths);
    persist_session_now(&mut app).unwrap();
    drop(app);
    std::fs::write(&paths[FILES - 10], "changed while closed").unwrap();

    let mut app = test_app(root.path());
    wait_for_background_io(&mut app);
    let combine = WorkspaceCommand::CombineTabsIntoTab {
        source_indices: (1..FILES).collect(),
        target_index: 0,
    };
    handle_command(&mut app, AppCommand::Workspace(combine));
    assert_eq!(app.tab_manager.tabs.len(), 1);
    // The files of the active tab are checked by the first frame that shows them.
    app.poll_background_io(&eframe::egui::Context::default());
    wait_for_background_io(&mut app);
    assert_all_checked(&app);
}

#[test]
fn files_that_all_change_on_disk_are_all_read_again() {
    let root = tempfile::tempdir().unwrap();
    let paths = write_files(root.path());
    let mut app = app_with_files(root.path(), &paths);
    for path in &paths {
        std::fs::write(path, "changed by another program").unwrap();
    }
    let ids: Vec<_> = buffers(&app).map(|buffer| buffer.id).collect();
    for id in ids {
        assert!(FileController::refresh_buffer_disk_state_by_id(
            &mut app, id
        ));
    }
    wait_for_background_io(&mut app);
    assert_all_checked(&app);
}

#[test]
fn save_all_saves_every_changed_file() {
    let root = tempfile::tempdir().unwrap();
    let names: Vec<_> = (0..FILES).map(|index| format!("{index:02}.txt")).collect();
    let tabs = names
        .iter()
        .map(|name| dirty_saved(root.path(), name, "edited"));
    let mut app = app_with_tabs(root.path(), tabs.collect());
    crate::app::app_state::workspace_controller::save_all_files(&mut app);
    // Each file is flushed to the disk, which others may be using.
    assert!(app.wait_for_background_io_idle_timeout(Duration::from_secs(60)));
    for (index, name) in names.iter().enumerate() {
        assert_eq!(read(&root.path().join(name)), "edited", "{name}");
        assert!(!buffer_at(&app, index).is_dirty, "{name}");
    }
}
