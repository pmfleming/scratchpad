use super::{BufferFreshness, FileController, ScratchpadApp, StatusDomain};
use crate::app::{
    app_state::{DeferredSave, PendingReloadBufferAction, PendingReloadMode, StatusSeverity},
    domain::{BufferId, BufferState, DiskFileState, ViewId},
    services::{
        background_io::LoadedPathResult,
        session_store::activity::{ActivityEvent, ActivityKind},
    },
};

use std::time::Instant;

impl FileController {
    pub(super) fn defer_save_for_observation(
        app: &mut ScratchpadApp,
        index: usize,
        encoding: Option<String>,
        bom: Option<bool>,
    ) -> bool {
        let id = app.tab_manager.tabs.as_slice()[index].active_buffer().id;
        let save = DeferredSave {
            encoding,
            bom,
            prompt: super::dialog::prompt_about(app, id),
            since: Instant::now(),
        };
        app.state.background_io.defer_save_until_observed(id, save)
    }

    pub(super) fn apply_disk_observation(
        app: &mut ScratchpadApp,
        action: PendingReloadBufferAction,
        results: Vec<LoadedPathResult>,
    ) {
        let deferred = action.resume_save.is_some();
        let name = action.buffer_name.clone();
        if !Self::apply_disk_observation_inner(app, action, results) && deferred {
            Self::report_deferred_save_lost(app, &name);
        }
    }

    pub(super) fn report_deferred_save_lost(app: &mut ScratchpadApp, name: &str) {
        app.state.status.set_warning_status_in_domain(
            StatusDomain::File,
            format!("Save of {name} did not complete because its disk check failed or was superseded. Review the file and save again."),
        );
        app.state.window.saves_before_exit.stay_open();
    }

    fn retry_observed_save(app: &mut ScratchpadApp, action: &PendingReloadBufferAction) -> bool {
        let Some(save) = action.resume_save.clone() else {
            return false;
        };
        let Some(buffer) = app.tab_manager.buffer_by_id(action.buffer_id) else {
            return false;
        };
        if !buffer
            .path
            .as_deref()
            .is_some_and(|path| crate::app::paths_match(path, &action.expected_path))
        {
            return false;
        }
        if app
            .state
            .background_io
            .defer_save_until_observed(action.buffer_id, save.clone())
        {
            return true;
        }
        let Some(mut retry) =
            PendingReloadBufferAction::new(buffer, PendingReloadMode::ObserveDiskChange)
        else {
            return false;
        };
        retry.resume_save = Some(save);
        app.queue_background_path_loads(
            vec![retry.expected_path.clone()],
            crate::app::app_state::PendingBackgroundAction::ReloadBuffer(retry),
        );
        true
    }

    fn apply_disk_observation_inner(
        app: &mut ScratchpadApp,
        mut action: PendingReloadBufferAction,
        results: Vec<LoadedPathResult>,
    ) -> bool {
        if action.expected_epoch != app.state.persistence.session_store.history_epoch() {
            return Self::retry_observed_save(app, &action);
        }
        let Some((index, result)) = Self::resolve_background_result(app, &action, results) else {
            return Self::retry_observed_save(app, &action);
        };
        let Some(buffer) = app.tab_manager.tabs.as_slice()[index].buffer_by_id(action.buffer_id)
        else {
            return false;
        };
        if buffer.observed_disk_digest != action.expected_observed_digest
            || buffer.observed_disk_missing != action.expected_missing
        {
            return Self::retry_observed_save(app, &action);
        }
        // A second change may arrive while the first read is in flight. Retry
        // before applying it (or resuming Save), even if that watcher was coalesced.
        if result.result.is_ok() && Self::changed_since_read(app, &mut action, &result) {
            if action.resume_save.is_some() {
                return Self::retry_observed_save(app, &action);
            }
            Self::refresh_buffer_disk_state_by_id(app, action.buffer_id);
            return true;
        }
        let applied = match result.result {
            Ok(loaded) => {
                Self::apply_observed_contents(app, index, &action, loaded, result.disk_state)
            }
            Err(_) if result.missing => {
                Self::mark_buffer_missing_on_disk(app, index, action.buffer_id);
                true
            }
            Err(error) => {
                Self::apply_observation_read_failure(app, index, &action, result.disk_state, error);
                false
            }
        };
        applied && Self::resume_observed_save(app, index, action)
    }

    /// Whether the file is another one than was read. While the disk does not
    /// say, the save of `action` waits for its answer, and the text is taken.
    fn changed_since_read(
        app: &mut ScratchpadApp,
        action: &mut PendingReloadBufferAction,
        read: &LoadedPathResult,
    ) -> bool {
        let checks = &mut app.state.background_io.file_checks;
        let known = read.disk_state.clone();
        if let Some(state) = checks.ask(action.buffer_id, &action.expected_path, known) {
            return state.as_ref().ok() != read.disk_state.as_ref();
        }
        if let Some(save) = action.resume_save.take() {
            checks.defer_save(action.buffer_id, &save);
        }
        false
    }

    /// Reloads a clean, unchanged buffer from the observed contents, or records
    /// the new disk baseline beside local work that must be kept.
    fn apply_observed_contents(
        app: &mut ScratchpadApp,
        index: usize,
        action: &PendingReloadBufferAction,
        loaded: BufferState,
        disk_state: Option<DiskFileState>,
    ) -> bool {
        let Some(buffer) = app.tab_manager.tabs.as_slice()[index].buffer_by_id(action.buffer_id)
        else {
            return false;
        };
        let digest = loaded.observed_disk_digest.clone();
        let changed = digest != buffer.observed_disk_digest;
        let keep_local =
            buffer.is_dirty || buffer.document().revision_key() != action.expected_revision;
        if changed && !keep_local {
            return Self::replace_buffer_from_loaded_buffer(
                app,
                index,
                action.buffer_id,
                loaded,
                disk_state,
                PendingReloadMode::ObserveDiskChange,
            )
            .is_some();
        }
        let Some(buffer) =
            app.tab_manager.tabs.as_mut_slice()[index].buffer_by_id_mut(action.buffer_id)
        else {
            return false;
        };
        buffer.disk_state = disk_state;
        buffer.observed_disk_digest = digest;
        buffer.observed_disk_missing = false;
        if changed {
            buffer.mark_conflict_on_disk(buffer.disk_state.clone());
            app.state
                .persistence
                .pending_activity
                .push(ActivityEvent::new(ActivityKind::DiskConflict, buffer));
            app.state.status.set_warning_status_in_domain(
                StatusDomain::Disk,
                format!("{} changed on disk. Local work kept.", action.buffer_name),
            );
        } else if buffer.freshness == BufferFreshness::MissingOnDisk {
            // The file reappeared without changing since it was last observed.
            buffer.freshness = if buffer.saved_digest() == buffer.observed_disk_digest.as_deref() {
                BufferFreshness::InSync
            } else {
                BufferFreshness::ConflictOnDisk
            };
        }
        app.tab_manager.mark_session_dirty();
        true
    }

    fn apply_observation_read_failure(
        app: &mut ScratchpadApp,
        index: usize,
        action: &PendingReloadBufferAction,
        disk_state: Option<DiskFileState>,
        error: String,
    ) {
        let Some(buffer) =
            app.tab_manager.tabs.as_mut_slice()[index].buffer_by_id_mut(action.buffer_id)
        else {
            return;
        };
        buffer.mark_stale_on_disk(disk_state);
        app.state.status.set_status_with_detail(
            StatusSeverity::Warning,
            StatusDomain::Disk,
            format!("Could not read {} after a disk change.", action.buffer_name),
            error,
        );
        app.tab_manager.mark_session_dirty();
    }

    fn resume_observed_save(
        app: &mut ScratchpadApp,
        index: usize,
        action: PendingReloadBufferAction,
    ) -> bool {
        action.resume_save.is_none_or(|save| {
            let Some(view) = Self::view_of(app, index, action.buffer_id) else {
                return false;
            };
            app.tab_manager.tabs.as_mut_slice()[index].activate_view(view);
            let queued = if let Some(encoding) = &save.encoding {
                Self::save_file_with_encoding_at(app, index, encoding, save.bom)
            } else {
                Self::save_file_at(app, index)
            };
            Self::finish_deferred_save(app, action.buffer_id, &save, queued);
            true
        })
    }

    /// Goes on with a save that waited for the disk to say how its file is.
    pub(super) fn resume_checked_save(
        app: &mut ScratchpadApp,
        index: usize,
        buffer_id: BufferId,
        save: &DeferredSave,
    ) {
        let Some(view) = Self::view_of(app, index, buffer_id) else {
            return;
        };
        app.tab_manager.tabs.as_mut_slice()[index].activate_view(view);
        let queued = if let Some(encoding) = &save.encoding {
            Self::save_checked_file_with_encoding_at(app, index, encoding, save.bom)
        } else {
            Self::save_checked_file_at(app, index)
        };
        Self::finish_deferred_save(app, buffer_id, save, queued);
    }

    fn view_of(app: &ScratchpadApp, index: usize, buffer_id: BufferId) -> Option<ViewId> {
        let views = app.tab_manager.tabs.as_slice().get(index)?.layout.views();
        let view = views.iter().find(|view| view.buffer_id == buffer_id)?;
        Some(view.id)
    }

    /// The prompt that asked for `save` is answered once the save queues.
    fn finish_deferred_save(
        app: &mut ScratchpadApp,
        buffer_id: BufferId,
        save: &DeferredSave,
        queued: bool,
    ) {
        let on_screen = app.tab_manager.pending_action;
        if let Some(prompt) = save.prompt.filter(|prompt| on_screen == Some(*prompt))
            && queued
        {
            crate::app::commands::finish_prompt_after_save(app, prompt, buffer_id);
        }
    }
}
