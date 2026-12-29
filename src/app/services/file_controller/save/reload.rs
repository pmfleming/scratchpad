use super::{
    BufferId, DiskFileState, FileController, PendingBackgroundAction, ScratchpadApp, StatusDomain,
    diagnostics,
};
use crate::app::{
    app_state::{PendingReloadBufferAction, PendingReloadMode, StatusSeverity},
    domain::BufferState,
    services::background_io::LoadedPathResult,
};

impl FileController {
    pub(crate) fn reload_buffer_from_disk(app: &mut ScratchpadApp, index: usize) -> bool {
        let Some(index) = Self::load_for_file_change(app, index) else {
            return false;
        };
        let Some(action) = app.tab_manager.tabs.as_slice().get(index).and_then(|tab| {
            PendingReloadBufferAction::new(tab.active_buffer(), PendingReloadMode::ExplicitReload)
        }) else {
            return false;
        };
        if Self::has_pending_reload_for_buffer(app, action.buffer_id) {
            return true;
        }
        app.queue_background_path_loads(
            vec![action.expected_path.clone()],
            PendingBackgroundAction::ReloadBuffer(action),
        );
        true
    }

    pub(crate) fn reopen_buffer_with_encoding(
        app: &mut ScratchpadApp,
        index: usize,
        encoding_name: &str,
    ) -> bool {
        let Some(index) = Self::load_for_file_change(app, index) else {
            return false;
        };
        let buffer = app.tab_manager.tabs[index].active_buffer();
        if buffer.is_dirty {
            app.state.status.set_warning_status_in_domain(
                StatusDomain::Encoding,
                "Save or discard changes before reopening with a different encoding.",
            );
            return false;
        }
        let Some(action) =
            PendingReloadBufferAction::new(buffer, PendingReloadMode::ReopenWithEncoding)
        else {
            app.state.status.set_warning_status_in_domain(
                StatusDomain::Encoding,
                "Save this file before reopening it with another encoding.",
            );
            return false;
        };
        if Self::has_pending_reopen_with_encoding_for_buffer(app, action.buffer_id) {
            return true;
        }
        app.queue_background_path_load_with_encoding(
            action.expected_path.clone(),
            encoding_name.to_owned(),
            PendingBackgroundAction::ReopenWithEncoding(action),
        );
        true
    }

    pub(crate) fn apply_async_reload_buffer_result(
        app: &mut ScratchpadApp,
        action: PendingReloadBufferAction,
        results: Vec<LoadedPathResult>,
    ) {
        if action.mode == PendingReloadMode::ObserveDiskChange {
            Self::apply_disk_observation(app, action, results);
            return;
        }
        let Some((index, result)) = Self::resolve_background_result(app, &action, results) else {
            return;
        };
        let Some(buffer) = app
            .tab_manager
            .tabs
            .as_mut_slice()
            .get_mut(index)
            .and_then(|tab| tab.buffer_by_id_mut(action.buffer_id))
        else {
            return;
        };
        // Explicit reload may discard the edits that existed when requested, never
        // edits made while I/O was pending (even if subsequently saved/undone).
        let changed = buffer.document().revision_key() != action.expected_revision;
        let requires_clean = action.mode != PendingReloadMode::ExplicitReload;
        if changed || (requires_clean && buffer.is_dirty) {
            app.state.status.set_warning_status_in_domain(
                action.mode.status_domain(),
                format!(
                    "{} changed while loading. Kept the current text.",
                    action.buffer_name
                ),
            );
            return;
        }
        match result.result {
            Ok(loaded) => {
                let message = action.mode.success_message(&action.buffer_name, &loaded);
                if Self::replace_buffer_from_loaded_buffer(
                    app,
                    index,
                    action.buffer_id,
                    loaded,
                    result.disk_state,
                    action.mode,
                )
                .is_some()
                {
                    app.state
                        .status
                        .set_info_status_in_domain(action.mode.status_domain(), message);
                }
            }
            Err(error) => {
                diagnostics::record_io_error(
                    "reload_file",
                    Some(&action.expected_path),
                    "file_controller::save",
                    &error,
                );
                app.state.status.set_status_with_detail(
                    StatusSeverity::Error,
                    action.mode.status_domain(),
                    format!("Could not reload {} from disk.", action.buffer_name),
                    error,
                );
            }
        }
    }

    pub(super) fn replace_buffer_from_loaded_buffer(
        app: &mut ScratchpadApp,
        index: usize,
        buffer_id: BufferId,
        loaded: BufferState,
        disk_state: Option<DiskFileState>,
        mode: PendingReloadMode,
    ) -> Option<()> {
        let tab = app.tab_manager.tabs.as_mut_slice().get_mut(index)?;
        let mark_auto_reloaded = mode == PendingReloadMode::ObserveDiskChange;
        let source = match mode {
            PendingReloadMode::ObserveDiskChange => {
                Some(crate::app::domain::buffer::PieceSource::External)
            }
            PendingReloadMode::ReopenWithEncoding => {
                Some(crate::app::domain::buffer::PieceSource::Load)
            }
            PendingReloadMode::ExplicitReload => None,
        };
        let before = mark_auto_reloaded
            .then(|| {
                tab.buffer_by_id(buffer_id)
                    .map(BufferState::document_snapshot)
            })
            .flatten();
        let buffer = tab.replace_buffer_from_loaded_source(buffer_id, loaded, source)?;
        buffer.is_dirty = false;
        // The text is the disk file's now.
        buffer.document_mut().clear_save_delta();
        if mark_auto_reloaded {
            buffer.disk_state = disk_state;
            buffer.freshness = crate::app::domain::BufferFreshness::AutoReloaded;
        } else {
            buffer.disk_state = disk_state;
            buffer.freshness = crate::app::domain::BufferFreshness::InSync;
        }
        let refresh = Self::deferred_buffer_refresh(buffer);
        app.tab_manager.note_changed_in_place();
        crate::app::app_state::search_runtime::mark_search_dirty(app);
        app.tab_manager.mark_session_dirty();
        Self::queue_deferred_buffer_refreshes(app, refresh);
        if let Some(before) = before {
            app.compare_reloaded_lines(buffer_id, before);
        }
        Some(())
    }

    pub(super) fn resolve_background_result(
        app: &mut ScratchpadApp,
        action: &PendingReloadBufferAction,
        results: Vec<LoadedPathResult>,
    ) -> Option<(usize, LoadedPathResult)> {
        let [result]: [LoadedPathResult; 1] = results.try_into().ok()?;
        if !crate::app::paths_match(&result.path, &action.expected_path) {
            return None;
        }
        let index = crate::app::app_state::workspace::mutation::tab_index_for_buffer(
            app,
            action.buffer_id,
        )?;
        let buffer = app
            .tab_manager
            .tabs
            .as_slice()
            .get(index)?
            .buffer_by_id(action.buffer_id)?;
        // A completed save or newer reload supersedes this request's disk baseline.
        (buffer
            .path
            .as_deref()
            .is_some_and(|path| crate::app::paths_match(path, &action.expected_path))
            && buffer.disk_state == action.previous_disk_state)
            .then_some((index, result))
    }
}

impl PendingReloadMode {
    fn status_domain(self) -> StatusDomain {
        if self == Self::ReopenWithEncoding {
            StatusDomain::Encoding
        } else {
            StatusDomain::Disk
        }
    }

    fn success_message(self, name: &str, loaded: &BufferState) -> String {
        if self == Self::ReopenWithEncoding {
            format!("Reopened {name} with {}.", loaded.format.encoding_label())
        } else {
            format!("Reloaded {name} from disk.")
        }
    }
}
