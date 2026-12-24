use super::FileController;
use crate::app::app_state::{
    PendingBackgroundAction, PendingReloadBufferAction, PendingReloadMode, ScratchpadApp,
    StatusDomain,
};
use crate::app::{
    diagnostics,
    domain::{BufferId, DiskFileState},
    services::{
        file_checks::LateCheck,
        session_store::activity::{ActivityEvent, ActivityKind},
    },
};
use std::path::{Path, PathBuf};

impl FileController {
    pub(crate) fn refresh_active_buffer_disk_state(app: &mut ScratchpadApp) -> bool {
        Self::refresh_buffer_disk_state(app, app.tab_manager.active_tab_index)
    }
    pub(crate) fn refresh_buffer_disk_state_by_id(
        app: &mut ScratchpadApp,
        buffer_id: BufferId,
    ) -> bool {
        let Some((index, path)) = Self::find_buffer_location(app, buffer_id) else {
            return false;
        };
        Self::refresh_buffer_disk_state_for_path(app, index, buffer_id, path)
    }
    pub(super) fn refresh_buffer_disk_state(app: &mut ScratchpadApp, index: usize) -> bool {
        let Some(target) = Self::active_buffer_path(app, index) else {
            return false;
        };
        Self::refresh_buffer_disk_state_for_path(app, index, target.buffer_id, target.path)
    }
    fn refresh_buffer_disk_state_for_path(
        app: &mut ScratchpadApp,
        index: usize,
        buffer_id: BufferId,
        path: PathBuf,
    ) -> bool {
        if !Self::compares_with_disk(app, index, buffer_id) {
            return false;
        }
        let known = app.tab_manager.tabs.as_slice()[index]
            .buffer_by_id(buffer_id)
            .and_then(|buffer| buffer.disk_state.clone());
        let checks = &mut app.state.background_io.file_checks;
        match checks.ask(buffer_id, &path, known) {
            Some(answer) => Self::apply_disk_state(app, index, buffer_id, &path, answer),
            None => false,
        }
    }
    /// Not while the file is being saved, or before its text is there.
    fn compares_with_disk(app: &ScratchpadApp, index: usize, buffer_id: BufferId) -> bool {
        let saving = app
            .state
            .background_io
            .has_pending_save_for_buffer(buffer_id);
        let buffer = app.tab_manager.tabs.as_slice()[index].buffer_by_id(buffer_id);
        !saving
            && !app.tab_manager.cold_session_tabs().contains_key(&index)
            && buffer.is_some_and(|buffer| !buffer.is_loading_preview)
    }
    fn apply_disk_state(
        app: &mut ScratchpadApp,
        index: usize,
        buffer_id: BufferId,
        path: &Path,
        answer: std::io::Result<DiskFileState>,
    ) -> bool {
        match answer {
            Ok(state) => Self::handle_refreshed_disk_state(app, index, buffer_id, state),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Self::mark_buffer_missing_on_disk(app, index, buffer_id)
            }
            Err(error) => {
                diagnostics::record_io_error(
                    "refresh_disk_state",
                    Some(path),
                    "file_controller::save",
                    &error,
                );
                false
            }
        }
    }
    /// Goes on with the files whose disk took its time to answer.
    pub(crate) fn apply_late_file_checks(app: &mut ScratchpadApp) {
        for _ in 0..64 {
            let Some((buffer_id, check, answer)) =
                app.state.background_io.file_checks.next_answered()
            else {
                return;
            };
            Self::apply_late_file_check(app, buffer_id, check, answer);
        }
        app.state.background_io.tx.notify_repaint();
    }
    fn apply_late_file_check(
        app: &mut ScratchpadApp,
        buffer_id: BufferId,
        check: LateCheck,
        answer: std::io::Result<DiskFileState>,
    ) {
        let Some((index, path)) = Self::find_buffer_location(app, buffer_id) else {
            if check.save.is_some() {
                let name = check.path.file_name().unwrap_or_default();
                Self::report_deferred_save_lost(app, &name.to_string_lossy());
            }
            return;
        };
        let buffer = app.tab_manager.tabs.as_slice()[index].buffer_by_id(buffer_id);
        if check.is_outdated(&path, buffer.and_then(|buffer| buffer.disk_state.as_ref())) {
            Self::refresh_buffer_disk_state_for_path(app, index, buffer_id, path);
        } else if Self::compares_with_disk(app, index, buffer_id) {
            Self::apply_disk_state(app, index, buffer_id, &path, answer);
        }
        if let Some(save) = check.save
            && !app
                .state
                .background_io
                .defer_save_until_observed(buffer_id, save.clone())
        {
            Self::resume_checked_save(app, index, buffer_id, &save);
        }
    }
    fn handle_refreshed_disk_state(
        app: &mut ScratchpadApp,
        index: usize,
        buffer_id: BufferId,
        state: DiskFileState,
    ) -> bool {
        let Some(buffer) = app.tab_manager.tabs.as_slice()[index].buffer_by_id(buffer_id) else {
            return false;
        };
        if buffer.disk_state.as_ref() == Some(&state) && !buffer.observed_disk_missing {
            return false;
        }
        if Self::has_pending_reload_for_buffer(app, buffer_id) {
            return true;
        }
        let Some(action) =
            PendingReloadBufferAction::new(buffer, PendingReloadMode::ObserveDiskChange)
        else {
            return false;
        };
        app.queue_background_path_loads(
            vec![action.expected_path.clone()],
            PendingBackgroundAction::ReloadBuffer(action),
        );
        true
    }
    pub(super) fn mark_buffer_missing_on_disk(
        app: &mut ScratchpadApp,
        index: usize,
        buffer_id: BufferId,
    ) -> bool {
        let Some(buffer) = app.tab_manager.tabs.as_mut_slice()[index].buffer_by_id_mut(buffer_id)
        else {
            return false;
        };
        if buffer.observed_disk_missing {
            return false;
        }
        buffer.disk_state = None;
        buffer.mark_missing_on_disk();
        buffer.observed_disk_missing = true;
        buffer.pending_disk_observation = false;
        let event = ActivityEvent::new(ActivityKind::Missing, buffer);
        let name = buffer.name.clone();
        app.state.persistence.pending_activity.push(event);
        app.tab_manager.mark_session_dirty();
        app.state.status.set_warning_status_in_domain(
            StatusDomain::Disk,
            format!("{name} is missing on disk."),
        );
        true
    }
}
