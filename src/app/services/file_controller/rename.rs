use super::FileController;
use crate::app::CanonicalPathKey;
use crate::app::app_state::{ScratchpadApp, StatusDomain, StatusSeverity};
use crate::app::commands::{AppCommand, WorkspaceCommand};
use crate::app::diagnostics;
use crate::app::domain::{BufferFreshness, BufferState};
use crate::app::services::file_service::FileService;
use std::io;
use std::path::{Component, Path, PathBuf};

impl FileController {
    pub(crate) fn rename_tab(app: &mut ScratchpadApp, index: usize, requested_name: &str) -> bool {
        let Some(index) = Self::load_for_file_change(app, index) else {
            return false;
        };

        let normalized_name = match normalize_requested_name(requested_name) {
            Ok(name) => name,
            Err(error) => {
                diagnostics::record_warning(
                    "rename_validate_name",
                    None,
                    "file_controller::rename",
                    error.to_string(),
                );
                app.state.status.set_status_with_detail(
                    StatusSeverity::Warning,
                    StatusDomain::File,
                    "Could not rename this file.",
                    error.to_string(),
                );
                return false;
            }
        };

        let buffer = app.tab_manager.tabs.as_slice()[index].active_buffer();
        if buffer.name == normalized_name {
            crate::app::app_state::workspace::clear_status_message(app);
            return true;
        }
        let saving = buffer.path.is_some() && app.state.background_io.is_saving_buffer(buffer.id);
        if let Some((domain, message)) = rename_blocked(buffer, saving) {
            app.state
                .status
                .set_warning_status_in_domain(domain, message);
            return false;
        }
        let (buffer_id, current_name, current_path) =
            (buffer.id, buffer.name.clone(), buffer.path.clone());
        // Without a file yet, only the name it will be saved under changes.
        let move_file = if buffer.awaits_first_save() {
            require_free_name
        } else {
            FileService::rename_path
        };

        let Ok(target_path) =
            target_path_for_rename(app, current_path.as_deref(), &normalized_name)
        else {
            return false;
        };
        if activate_conflicting_rename_target(app, buffer_id, target_path.as_deref())
            || !rename_path_on_disk(
                app,
                current_path.as_deref(),
                target_path.as_deref(),
                move_file,
            )
        {
            return false;
        }

        finish_rename(
            app,
            index,
            buffer_id,
            current_name,
            normalized_name,
            target_path,
        );
        true
    }
}

/// Why the buffer cannot be renamed now: it is the settings file, its file is
/// still being saved under the old name, or the file's on-disk state has to be
/// resolved first.
fn rename_blocked(buffer: &BufferState, saving: bool) -> Option<(StatusDomain, String)> {
    if buffer.is_settings_file {
        let message = "Rename is unavailable for the settings file.";
        return Some((StatusDomain::Settings, message.to_owned()));
    }
    if saving {
        let message = "This file is still being saved. Rename it once that is done.";
        return Some((StatusDomain::File, message.to_owned()));
    }
    let unresolved = matches!(
        buffer.freshness,
        BufferFreshness::ConflictOnDisk
            | BufferFreshness::MissingOnDisk
            | BufferFreshness::StaleOnDisk
    );
    if buffer.path.is_none() || !unresolved {
        return None;
    }
    let message = buffer
        .disk_status_message()
        .unwrap_or_else(|| "Resolve the on-disk state before renaming this file.".to_owned());
    Some((StatusDomain::Disk, message))
}

fn target_path_for_rename(
    app: &mut ScratchpadApp,
    current_path: Option<&Path>,
    normalized_name: &str,
) -> Result<Option<PathBuf>, ()> {
    let Some(path) = current_path else {
        return Ok(None);
    };
    renamed_path(path, normalized_name)
        .map(Some)
        .map_err(|error| {
            diagnostics::record_io_error(
                "rename_build_target_path",
                Some(path),
                "file_controller::rename",
                &error,
            );
            app.state.status.set_status_with_detail(
                StatusSeverity::Error,
                StatusDomain::File,
                "Could not rename this file.",
                error.to_string(),
            );
        })
}

fn activate_conflicting_rename_target(
    app: &mut ScratchpadApp,
    buffer_id: crate::app::domain::BufferId,
    target_path: Option<&Path>,
) -> bool {
    let Some(target_path) = target_path else {
        return false;
    };
    let target_key = CanonicalPathKey::from_path(target_path);
    let Some((owner_buffer_id, tab_index, view_id)) = app.tab_manager.path_owner(&target_key)
    else {
        return false;
    };
    if owner_buffer_id == buffer_id {
        return false;
    }

    crate::app::commands::handle_command(
        app,
        AppCommand::Workspace(WorkspaceCommand::ActivateTab { index: tab_index }),
    );
    crate::app::commands::handle_command(
        app,
        AppCommand::Workspace(WorkspaceCommand::ActivateView { view_id }),
    );
    app.state
        .status
        .set_warning_status_in_domain(StatusDomain::File, "That file is already open.");
    true
}

/// The check that takes the place of moving a file where there is none yet.
fn require_free_name(_current: &Path, target: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(target) {
        Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn rename_path_on_disk(
    app: &mut ScratchpadApp,
    current_path: Option<&Path>,
    target_path: Option<&Path>,
    move_file: fn(&Path, &Path) -> io::Result<()>,
) -> bool {
    let (Some(current_path), Some(target_path)) = (current_path, target_path) else {
        return true;
    };
    if current_path == target_path {
        return true;
    }
    if let Err(error) = move_file(current_path, target_path) {
        diagnostics::record_io_error_with_details(
            "rename_file",
            Some(current_path),
            "file_controller::rename",
            &error,
            [("target_path", target_path.display().to_string())],
        );
        if error.kind() == io::ErrorKind::AlreadyExists {
            app.state.status.set_warning_status_in_domain(
                StatusDomain::File,
                "Another file in this folder has that name. Choose a different one.",
            );
            return false;
        }
        app.state.status.set_status_with_detail(
            StatusSeverity::Error,
            StatusDomain::File,
            "Could not rename this file.",
            error.to_string(),
        );
        return false;
    }
    true
}

fn finish_rename(
    app: &mut ScratchpadApp,
    index: usize,
    buffer_id: crate::app::domain::BufferId,
    current_name: String,
    normalized_name: String,
    target_path: Option<PathBuf>,
) {
    let settings_path = crate::app::app_state::settings_state::settings_path(app).to_path_buf();
    let old_key = app.tab_manager.tabs.as_slice()[index]
        .active_buffer()
        .path_key
        .clone();
    let new_key = target_path.as_deref().map(CanonicalPathKey::from_path);
    {
        let buffer = app.tab_manager.tabs.as_mut_slice()[index].active_buffer_mut();
        buffer.set_name(normalized_name.clone());
        if let Some(target_path) = target_path {
            buffer.set_path(Some(target_path.clone()));
            // The state it was last compared with stays: if another program
            // changed the file meanwhile, the next check has to notice.
            buffer.document_mut().seal_history_group();
            buffer.freshness = BufferFreshness::InSync;
            buffer.is_settings_file = crate::app::paths_match(&target_path, &settings_path);
        }
    }
    app.tab_manager.rebuild_buffer_tab_index();
    if let Some(old_key) = old_key {
        debug_assert_ne!(
            app.tab_manager
                .path_tab_index
                .get(&old_key)
                .map(|owner| owner.0),
            Some(buffer_id),
            "old rename path key was not removed"
        );
    }
    if let Some(new_key) = new_key {
        debug_assert_eq!(
            app.tab_manager
                .path_tab_index
                .get(&new_key)
                .map(|owner| owner.0),
            Some(buffer_id),
            "new rename path key was not inserted exactly once"
        );
    }

    app.state.status.set_info_status_in_domain(
        StatusDomain::File,
        format!("Renamed {current_name} to {normalized_name}."),
    );
    app.tab_manager.mark_session_dirty();
    app.apply_current_tab_ordering();
    crate::app::app_state::workspace::request_session_persist(app);
}

fn normalize_requested_name(requested_name: &str) -> io::Result<String> {
    let trimmed = requested_name.trim();
    if trimmed.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "tab name cannot be empty",
        ));
    }

    let requested_path = Path::new(trimmed);
    if requested_path
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "enter a file name, not a path",
        ));
    }

    let mut file_name = requested_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid tab name"))?;

    if Path::new(&file_name).extension().is_none() {
        file_name.push_str(".txt");
    }

    Ok(file_name)
}

fn renamed_path(path: &Path, file_name: &str) -> io::Result<PathBuf> {
    let parent = path.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "cannot rename a file without a parent directory",
        )
    })?;
    Ok(parent.join(file_name))
}

#[cfg(test)]
mod tests {
    use super::FileController;
    use crate::app::ScratchpadApp;
    use crate::app::app_state::test_support::{
        disk_buffer, test_app_with_tabs, wait_for_background_io, write_file,
    };
    use crate::app::domain::{BufferState, TabManager, WorkspaceTab};
    use crate::app::services::file_service::FileService;
    use crate::app::services::session_store::SessionStore;

    #[test]
    fn rename_tab_moves_disk_file_and_updates_buffer_identity() {
        let directory = tempfile::tempdir().unwrap();
        let old_path = directory.path().join("old.txt");
        let new_path = directory.path().join("new.txt");
        std::fs::write(&old_path, "content").unwrap();
        let mut buffer = BufferState::new(
            "old.txt".to_owned(),
            "content".to_owned(),
            Some(old_path.clone()),
        );
        buffer.sync_to_disk_state(FileService::read_disk_state(&old_path).ok());
        let mut app =
            ScratchpadApp::with_session_store(SessionStore::new(directory.path().join("session")));
        app.set_session_persist_on_drop(false);
        app.tab_manager = TabManager::for_test_tabs(vec![WorkspaceTab::new(buffer)]);

        assert!(FileController::rename_tab(&mut app, 0, "new.txt"));

        assert!(!old_path.exists());
        assert_eq!(std::fs::read_to_string(&new_path).unwrap(), "content");
        let buffer = app.tab_manager.tabs.as_slice()[0].active_buffer();
        assert_eq!(buffer.name, "new.txt");
        assert_eq!(buffer.path.as_deref(), Some(new_path.as_path()));
    }

    #[test]
    fn a_file_that_has_the_new_name_is_not_replaced() {
        let root = tempfile::tempdir().unwrap();
        let mine = write_file(root.path(), "mine.txt", "mine");
        let theirs = write_file(root.path(), "theirs.txt", "theirs");
        let tab = WorkspaceTab::new(disk_buffer(&mine, "mine"));
        let mut app = test_app_with_tabs(root.path(), vec![tab]);
        assert!(!FileController::rename_tab(&mut app, 0, "theirs.txt"));
        assert_eq!(std::fs::read_to_string(&mine).unwrap(), "mine");
        assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "theirs");
        let buffer = app.tab_manager.tabs[0].active_buffer();
        assert_eq!(buffer.path.as_deref(), Some(mine.as_path()));
        let message = &app.state.status.current.as_ref().unwrap().text;
        assert!(message.contains("has that name"), "{message}");
    }

    #[test]
    fn a_file_that_is_not_on_disk_yet_is_renamed_before_its_first_save() {
        let root = tempfile::tempdir().unwrap();
        let theirs = write_file(root.path(), "theirs.txt", "theirs");
        let path = root.path().join("new.txt");
        let mut buffer = BufferState::new("new.txt".into(), "text".into(), Some(path.clone()));
        (buffer.is_dirty, buffer.observed_disk_missing) = (true, true);
        assert!(buffer.awaits_first_save());
        let mut app = test_app_with_tabs(root.path(), vec![WorkspaceTab::new(buffer)]);

        assert!(!FileController::rename_tab(&mut app, 0, "theirs.txt"));
        assert!(FileController::rename_tab(&mut app, 0, "better.txt"));
        assert!(app.tab_manager.tabs[0].active_buffer().awaits_first_save());
        let better = root.path().join("better.txt");
        assert!(!path.exists() && !better.exists(), "nothing is written yet");

        assert!(FileController::save_file_at(&mut app, 0));
        wait_for_background_io(&mut app);
        assert_eq!(std::fs::read_to_string(&better).unwrap(), "text");
        assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "theirs");
        assert!(!path.exists());
    }

    #[test]
    fn a_file_is_renamed_only_after_its_save() {
        let root = tempfile::tempdir().unwrap();
        let path = write_file(root.path(), "a.txt", "on disk");
        let mut buffer = disk_buffer(&path, "edited");
        buffer.is_dirty = true;
        let mut app = test_app_with_tabs(root.path(), vec![WorkspaceTab::new(buffer)]);
        assert!(FileController::save_file_at(&mut app, 0));
        assert!(!FileController::rename_tab(&mut app, 0, "b.txt"));
        wait_for_background_io(&mut app);
        assert!(FileController::rename_tab(&mut app, 0, "b.txt"));
        let renamed = std::fs::read_to_string(root.path().join("b.txt"));
        assert_eq!(renamed.unwrap(), "edited");
        assert!(!path.exists());
        assert!(!app.tab_manager.tabs[0].active_buffer().is_dirty);
    }

    #[test]
    fn rename_is_blocked_for_the_settings_file_and_unresolved_disk_state() {
        use super::rename_blocked;
        use crate::app::app_state::StatusDomain;
        use crate::app::domain::BufferFreshness;
        let buffer = |path: Option<&str>, freshness, settings| {
            let mut buffer = BufferState::new("a.txt".into(), String::new(), path.map(Into::into));
            (buffer.freshness, buffer.is_settings_file) = (freshness, settings);
            buffer
        };
        let blocked = |b: BufferState| rename_blocked(&b, false).map(|(domain, _)| domain);
        let settings = buffer(Some("a.txt"), BufferFreshness::InSync, true);
        assert_eq!(blocked(settings), Some(StatusDomain::Settings));
        for freshness in [BufferFreshness::InSync, BufferFreshness::AutoReloaded] {
            assert_eq!(blocked(buffer(Some("a.txt"), freshness, false)), None);
        }
        for freshness in [
            BufferFreshness::StaleOnDisk,
            BufferFreshness::ConflictOnDisk,
            BufferFreshness::MissingOnDisk,
        ] {
            assert_eq!(blocked(buffer(None, freshness, false)), None);
            let on_disk = buffer(Some("a.txt"), freshness, false);
            let message = on_disk.disk_status_message();
            assert_eq!(
                rename_blocked(&on_disk, false),
                Some((StatusDomain::Disk, message.unwrap()))
            );
        }
    }
}
